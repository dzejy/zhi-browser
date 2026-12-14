//! Validate only the published issuer's RS256 ID tokens. No embedded key,
//! key URL, token-selected endpoint, HMAC fallback or unsigned tokens.
use super::*;
use serde::Deserialize;

#[derive(Deserialize)]
struct Header {
    alg: String,
    kid: String,
}
#[derive(Deserialize)]
struct Jwks {
    keys: Vec<Jwk>,
}
#[derive(Deserialize)]
struct Jwk {
    kty: String,
    kid: Option<String>,
    alg: Option<String>,
    r#use: Option<String>,
    n: Option<String>,
    e: Option<String>,
}
#[derive(Deserialize)]
struct Claims {
    iss: String,
    aud: Audience,
    azp: Option<String>,
    sub: String,
    exp: u64,
    iat: u64,
    nbf: Option<u64>,
    nonce: Option<String>,
    email: Option<String>,
}
#[derive(Deserialize)]
#[serde(untagged)]
enum Audience {
    One(String),
    Many(Vec<String>),
}
impl Audience {
    fn valid(&self, client: &str, azp: Option<&str>) -> bool {
        if azp.is_some_and(|value| value != client) {
            return false;
        }
        match self {
            Self::One(value) => value == client,
            Self::Many(values) => {
                values.iter().any(|v| v == client) && (values.len() == 1 || azp == Some(client))
            }
        }
    }
}

pub(super) fn verify(
    token: &str,
    jwks: &[u8],
    client: &str,
    nonce: &str,
    refresh: bool,
    now: u64,
) -> Result<Identity, String> {
    if token.len() > 48 * 1024 || jwks.len() > 512 * 1024 || !valid_client(client) {
        return Err(INVALID.into());
    }
    let mut parts = token.split('.');
    let (Some(head), Some(payload), Some(signature), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(INVALID.into());
    };
    let decode = |s: &str| URL_SAFE_NO_PAD.decode(s).map_err(|_| INVALID);
    let header: Header = serde_json::from_slice(&decode(head)?).map_err(|_| INVALID)?;
    if header.alg != "RS256" || header.kid.is_empty() || header.kid.len() > 256 {
        return Err(INVALID.into());
    }
    let keys: Jwks = serde_json::from_slice(jwks).map_err(|_| INVALID)?;
    let mut candidates = keys
        .keys
        .iter()
        .filter(|j| j.kid.as_deref() == Some(header.kid.as_str()));
    let key = candidates.next().ok_or(INVALID)?;
    if candidates.next().is_some()
        || key.kty != "RSA"
        || key.alg.as_ref().is_some_and(|s| s != "RS256")
        || key.r#use.as_ref().is_some_and(|s| s != "sig")
    {
        return Err(INVALID.into());
    }
    let modulus = decode(key.n.as_deref().ok_or(INVALID)?)?;
    let exponent = decode(key.e.as_deref().ok_or(INVALID)?)?;
    let signature = decode(signature)?;
    if !matches!(modulus.len(), 256 | 384 | 512)
        || modulus[0] & 0x80 == 0
        || exponent != [1, 0, 1]
        || signature.len() != modulus.len()
    {
        return Err(INVALID.into());
    }
    let digest = Sha256::digest(&token.as_bytes()[..head.len() + 1 + payload.len()]);
    if !rsa::verify(&modulus, &exponent, &digest, &signature) {
        return Err(INVALID.into());
    }
    let decoded = Zeroizing::new(decode(payload)?);
    let claim: Claims = serde_json::from_slice(&decoded).map_err(|_| INVALID)?;
    if claim.iss != ISSUER
        || !claim.aud.valid(client, claim.azp.as_deref())
        || claim.exp <= now
        || claim.iat > now.saturating_add(60)
        || claim.iat >= claim.exp
        || claim.nbf.is_some_and(|v| v > now.saturating_add(60))
        || claim.sub.is_empty()
        || claim.sub.len() > 512
        || claim.sub.contains(char::is_control)
        || (!refresh || claim.nonce.is_some()) && claim.nonce.as_deref() != Some(nonce)
    {
        return Err(INVALID.into());
    }
    let email = claim
        .email
        .filter(|s| s.len() <= 320 && !s.contains(char::is_control));
    Ok(Identity {
        subject: claim.sub,
        email,
    })
}

#[cfg(not(windows))]
mod rsa {
    pub fn verify(_: &[u8], _: &[u8], _: &[u8], _: &[u8]) -> bool {
        false
    }
}

#[cfg(windows)]
mod rsa {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Security::Cryptography::*;

    struct Algorithm(BCRYPT_ALG_HANDLE);
    impl Drop for Algorithm {
        fn drop(&mut self) {
            unsafe {
                BCryptCloseAlgorithmProvider(self.0, 0);
            }
        }
    }
    struct Key(BCRYPT_KEY_HANDLE);
    impl Drop for Key {
        fn drop(&mut self) {
            unsafe {
                BCryptDestroyKey(self.0);
            }
        }
    }
    fn algorithm() -> Option<Algorithm> {
        let mut pointer = null_mut();
        // SAFETY: Windows constant algorithm id is NUL-terminated. A returned
        // handle has exactly one owner and is closed by Algorithm::drop.
        if unsafe { BCryptOpenAlgorithmProvider(&mut pointer, BCRYPT_RSA_ALGORITHM, null(), 0) } < 0
        {
            return None;
        }
        Some(Algorithm(pointer))
    }
    pub fn verify(n: &[u8], e: &[u8], hash: &[u8], sig: &[u8]) -> bool {
        let Some(alg) = algorithm() else { return false };
        let mut blob = Vec::new();
        // BCRYPT_RSAKEY_BLOB stores its six header fields in native Windows
        // byte order, followed by big-endian exponent and modulus.
        for field in [
            BCRYPT_RSAPUBLIC_MAGIC,
            n.len() as u32 * 8,
            e.len() as u32,
            n.len() as u32,
            0,
            0,
        ] {
            blob.extend(field.to_le_bytes());
        }
        blob.extend(e);
        blob.extend(n);
        let mut handle = null_mut();
        // SAFETY: all lengths were bounded before conversion. Import copies
        // the blob. Verification borrows the live signature, hash and key.
        unsafe {
            if BCryptImportKeyPair(
                alg.0,
                null_mut(),
                BCRYPT_RSAPUBLIC_BLOB,
                &mut handle,
                blob.as_ptr(),
                blob.len() as u32,
                0,
            ) < 0
            {
                return false;
            }
            let key = Key(handle);
            let padding = BCRYPT_PKCS1_PADDING_INFO {
                pszAlgId: BCRYPT_SHA256_ALGORITHM,
            };
            BCryptVerifySignature(
                key.0,
                (&raw const padding).cast(),
                hash.as_ptr(),
                hash.len() as u32,
                sig.as_ptr(),
                sig.len() as u32,
                BCRYPT_PAD_PKCS1,
            ) >= 0
        }
    }

    #[cfg(test)]
    pub(super) fn signed(claims: serde_json::Value) -> (String, Vec<u8>) {
        use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as b64};
        use serde_json::json;
        use sha2::{Digest, Sha256};
        let alg = algorithm().unwrap();
        let mut handle = null_mut();
        // Test-only ephemeral CNG key, no persistent container or private
        // material in the repository, account store, or test evidence.
        unsafe {
            assert_eq!(BCryptGenerateKeyPair(alg.0, &mut handle, 2048, 0), 0);
            let key = Key(handle);
            assert_eq!(BCryptFinalizeKeyPair(key.0, 0), 0);
            let mut blob = [0u8; 512];
            let mut size = 0;
            assert_eq!(
                BCryptExportKey(
                    key.0,
                    null_mut(),
                    BCRYPT_RSAPUBLIC_BLOB,
                    blob.as_mut_ptr(),
                    blob.len() as u32,
                    &mut size,
                    0
                ),
                0
            );
            assert_eq!(size, 24 + 3 + 256);
            let jwks = json!({"keys":[{"kty":"RSA","kid":"fixture","alg":"RS256","use":"sig",
                "e":b64.encode(&blob[24..27]),"n":b64.encode(&blob[27..size as usize])}]});
            let head = b64.encode(br#"{"alg":"RS256","kid":"fixture"}"#);
            let payload = b64.encode(claims.to_string().as_bytes());
            let signed = format!("{head}.{payload}");
            let hash = Sha256::digest(signed.as_bytes());
            let padding = BCRYPT_PKCS1_PADDING_INFO {
                pszAlgId: BCRYPT_SHA256_ALGORITHM,
            };
            let mut signature = [0u8; 256];
            assert_eq!(
                BCryptSignHash(
                    key.0,
                    (&raw const padding).cast(),
                    hash.as_ptr(),
                    32,
                    signature.as_mut_ptr(),
                    256,
                    &mut size,
                    BCRYPT_PAD_PKCS1
                ),
                0
            );
            assert_eq!(size, 256);
            (
                format!("{signed}.{}", b64.encode(signature)),
                jwks.to_string().into_bytes(),
            )
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn signed_identity_binds_issuer_audience_expiry_nonce_and_bytes() {
        let claims = json!({"iss":ISSUER,"aud":"oaiapp_fixture","sub":"synthetic","exp":1100,"iat":900,"nonce":"abc"});
        let (token, keys) = rsa::signed(claims.clone());
        let validate = |client, nonce, now| verify(&token, &keys, client, nonce, false, now);
        assert_eq!(
            validate("oaiapp_fixture", "abc", 1000).unwrap().subject,
            "synthetic"
        );
        assert!(validate("oaiapp_other", "abc", 1000).is_err());
        assert!(validate("oaiapp_fixture", "different", 1000).is_err());
        assert!(validate("oaiapp_fixture", "abc", 1100).is_err());
        let (head, rest) = token.split_once('.').unwrap();
        let (_, signature) = rest.split_once('.').unwrap();
        let mut forged = claims.clone();
        forged["sub"] = json!("other");
        let changed = format!(
            "{head}.{}.{signature}",
            URL_SAFE_NO_PAD.encode(forged.to_string())
        );
        assert!(verify(&changed, &keys, "oaiapp_fixture", "abc", false, 1000).is_err());
        let mut wrong_issuer = claims;
        wrong_issuer["iss"] = json!("https://fixture.invalid");
        let (token, keys) = rsa::signed(wrong_issuer);
        assert!(verify(&token, &keys, "oaiapp_fixture", "abc", false, 1000).is_err());
    }
}
