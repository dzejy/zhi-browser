//! Zhi Browser 5.0 model, research and Agent transport boundaries.
use serde::{Deserialize, Serialize};

mod agent;
mod chatgpt;
pub use chatgpt::{
    ChatAccount, ChatLogin, Logout, PlanModel, chat_host_id_from_hex, new_chat_host_id,
};
mod handoff;
pub use handoff::Handoff;
mod model;
#[cfg(windows)]
pub mod packages;
#[cfg(windows)]
mod pipe;
#[cfg(any(windows, test))]
mod rpc;
pub use agent::{
    AgentAction, AgentHub, AgentPolicy, Audit, Client, Effect, Grant, NotePermit, Request,
    agent_excerpt, agent_link,
};
pub mod recall;
mod research;
pub mod rules;
mod scrub;
mod stream;
mod translation;
pub mod work;
pub use translation::{Segment, Translation};
mod vault;
pub use model::*;
pub use research::*;
pub use vault::{Credential, ModelDirectory};

/// An opaque per-profile, per-snapshot slot. The caller also includes the
/// position so swapping two independently sealed chunks fails authentication.
pub fn seal_route_chunk(slot: &str, plain: &[u8]) -> Result<String, String> {
    if slot.is_empty() || slot.len() > 1024 || plain.is_empty() || plain.len() > 120 * 1024 {
        return Err("线路资料分块或本机标识无效".into());
    }
    vault::seal_bytes(&format!("route:{slot}"), plain)
}
pub fn open_route_chunk(slot: &str, sealed: &str) -> Result<zeroize::Zeroizing<Vec<u8>>, String> {
    if slot.is_empty() || slot.len() > 1024 {
        return Err("线路资料的本机标识无效".into());
    }
    let plain = vault::open_bytes(&format!("route:{slot}"), sealed)?;
    if plain.is_empty() || plain.len() > 120 * 1024 {
        return Err("线路资料分块大小异常".into());
    }
    Ok(plain)
}
#[cfg(all(test, windows))]
#[test]
fn private_route_chunks_are_bound_to_their_slots() {
    let mut input = vec![0xa5; 120 * 1024];
    let sealed = seal_route_chunk("host-sample:7:0", &input).unwrap();
    assert!(sealed.len() <= 256 * 1024);
    assert_eq!(
        &*open_route_chunk("host-sample:7:0", &sealed).unwrap(),
        &input
    );
    assert!(open_route_chunk("host-sample:7:1", &sealed).is_err());
    assert!(open_route_chunk("host-sample:8:0", &sealed).is_err());
    input.push(0);
    assert!(seal_route_chunk("host-sample:7:0", &input).is_err());
}
fn nonce() -> Result<u128, String> {
    let mut n = [0u8; 16];
    getrandom::fill(&mut n).map_err(|_| "无法创建随机标识")?;
    Ok(u128::from_le_bytes(n))
}

/// Supplied by the browser core, never copied from a client request.
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub workspace: u64,
    pub environment: u64,
    pub tab: u64,
    pub document: u64,
}
