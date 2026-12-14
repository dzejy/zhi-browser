//! A volatile, small-corpus latent semantic index. Each column represents
//! one explicitly selected record. No I/O, pretrained vocabulary or history.
use std::{
    collections::{HashMap, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
};
pub const MAX_RECORDS: usize = 60;
pub const MAX_CHARS: usize = 4096;
pub const MAX_QUERY: usize = 120;
const MAX_TERMS: usize = 2048;
const STOP: &str = "已停止构建本机索引";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Match {
    Exact,
    SharedWords,
    Related,
}
#[derive(Clone, Copy, Debug)]
pub struct Hit {
    pub index: usize,
    pub kind: Match,
    score: f64,
}
type Vector = Vec<(u64, f64)>;
pub struct Index {
    plain: Vec<String>,
    idf: HashMap<u64, f64>,
    columns: Vec<Vector>,
    axes: Vec<Vec<f64>>,
}
fn normalize(s: &str, limit: usize) -> String {
    s.chars()
        .take(limit)
        .flat_map(char::to_lowercase)
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}
fn term<T: Hash>(kind: u8, value: T) -> u64 {
    let mut h = DefaultHasher::new();
    kind.hash(&mut h);
    value.hash(&mut h);
    h.finish()
}
// CJK unigrams and bigrams preserve short titles. Alphabetic words and
// trigrams tolerate inflections; thresholds never decide a factual claim.
fn counts(text: &str) -> Vector {
    let mut dict = HashMap::<u64, f64>::new();
    let mut word = Vec::new();
    let mut last = None;
    for c in text.chars().chain([' ']) {
        let east = matches!(c as u32,0x3040..=0x30ff|0x3400..=0x9fff|0xac00..=0xd7a3|0xf900..=0xfaff|0x20000..=0x323af);
        if !east && c.is_alphanumeric() {
            last = None;
            word.push(c);
            continue;
        }
        if !word.is_empty() {
            *dict.entry(term(1, &word)).or_default() += 1.0;
            for tri in word.windows(3) {
                *dict.entry(term(2, tri)).or_default() += 0.22;
            }
            word.clear();
        }
        if east {
            *dict.entry(term(3, c)).or_default() += 0.45;
            if let Some(prev) = last {
                *dict.entry(term(4, (prev, c))).or_default() += 1.0;
            }
            last = Some(c);
        } else {
            last = None;
        }
    }
    let mut result: Vector = dict.into_iter().collect();
    if result.len() > MAX_TERMS {
        result.sort_unstable_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        result.truncate(MAX_TERMS);
    }
    result.sort_unstable_by_key(|v| v.0);
    result
}
fn weight(v: &mut Vector, idf: &HashMap<u64, f64>) {
    let mut squared = 0.;
    v.retain_mut(|(key, value)| {
        let Some(&w) = idf.get(key) else { return false };
        *value = value.ln_1p() * w;
        squared += *value * *value;
        true
    });
    let norm = squared.sqrt().max(1e-12);
    for (_, val) in v {
        *val /= norm
    }
}
fn dot(a: &Vector, b: &Vector) -> f64 {
    let (mut i, mut j, mut sum) = (0, 0, 0.);
    while i < a.len() && j < b.len() {
        match a[i].0.cmp(&b[j].0) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => {
                sum += a[i].1 * b[j].1;
                i += 1;
                j += 1
            }
        }
    }
    sum
}
// Right singular vectors of the weighted term-document matrix. A bounded
// symmetric Jacobi factorization works on at most 60 x 60 coefficients.
// Project X^T q onto the shared axes. Purely isolated documents retain
// their literal and lexical matches without creating indirect links.
fn shared_axes(rows: &[Vector], stop: &impl Fn() -> bool) -> Result<Vec<Vec<f64>>, String> {
    let n = rows.len();
    if n < 2 {
        return Ok(vec![]);
    }
    let mut gram = vec![vec![0.; n]; n];
    let mut vecs = gram.clone();
    for i in 0..n {
        if stop() {
            return Err(STOP.into());
        }
        vecs[i][i] = 1.;
        for j in 0..=i {
            let value = dot(&rows[i], &rows[j]);
            gram[i][j] = value;
            gram[j][i] = value;
        }
    }
    for _ in 0..16 {
        if stop() {
            return Err(STOP.into());
        }
        let mut changed = false;
        for a in 0..n {
            for b in a + 1..n {
                let cross = gram[a][b];
                if cross.abs() < 1e-10 {
                    continue;
                }
                changed = true;
                let delta = (gram[b][b] - gram[a][a]) / (2. * cross);
                let t = delta.signum() / (delta.abs() + delta.hypot(1.));
                let c = 1. / t.hypot(1.);
                let s = t * c;
                gram[a][a] -= t * cross;
                gram[b][b] += t * cross;
                gram[a][b] = 0.;
                gram[b][a] = 0.;
                for k in 0..n {
                    if k != a && k != b {
                        let (x, y) = (gram[a][k], gram[b][k]);
                        gram[a][k] = c * x - s * y;
                        gram[k][a] = gram[a][k];
                        gram[b][k] = s * x + c * y;
                        gram[k][b] = gram[b][k];
                    }
                    let (x, y) = (vecs[a][k], vecs[b][k]);
                    vecs[a][k] = c * x - s * y;
                    vecs[b][k] = s * x + c * y;
                }
            }
        }
        if !changed {
            break;
        }
    }
    let mut axes = (0..n).filter(|&i| gram[i][i] > 1.05).collect::<Vec<_>>();
    axes.sort_by(|&i, &j| gram[j][j].total_cmp(&gram[i][i]));
    axes.truncate((n as f64).sqrt().ceil().min(8.) as usize);
    Ok(axes
        .into_iter()
        .map(|i| std::mem::take(&mut vecs[i]))
        .collect())
}
impl Index {
    pub fn build(items: &[String], stop: impl Fn() -> bool) -> Result<Self, String> {
        if items.is_empty() || items.len() > MAX_RECORDS {
            return Err("请选择 1 至 60 项已固定的资料".into());
        }
        let mut plain = Vec::new();
        let mut columns = Vec::new();
        let mut idf = HashMap::<u64, f64>::new();
        for item in items {
            if stop() {
                return Err(STOP.into());
            }
            let text = normalize(item, MAX_CHARS);
            let row = counts(&text);
            for &(token, _) in &row {
                *idf.entry(token).or_default() += 1.;
            }
            plain.push(text);
            columns.push(row);
        }
        for df in idf.values_mut() {
            // Generic titles (e.g. the browser's "selected text" prefix)
            // should not create a topic shared by every unrelated record.
            *df = ((1. + items.len() as f64) / (1. + *df)).ln() + 0.05;
        }
        for row in &mut columns {
            weight(row, &idf)
        }
        let axes = shared_axes(&columns, &stop)?;
        if stop() {
            return Err(STOP.into());
        }
        Ok(Self {
            plain,
            columns,
            idf,
            axes,
        })
    }
    pub fn dimensions(&self) -> usize {
        self.axes.len()
    }
    pub fn search(&self, query: &str, related: bool) -> Result<Vec<Hit>, String> {
        if query.trim().is_empty() || query.chars().count() > MAX_QUERY {
            return Err("请输入 1 至 120 字的检索内容".into());
        }
        let q = normalize(query, MAX_QUERY);
        let mut v = counts(&q);
        weight(&mut v, &self.idf);
        let direct = self
            .columns
            .iter()
            .map(|row| dot(row, &v))
            .collect::<Vec<_>>();
        let peak = direct.iter().copied().fold(0., f64::max);
        let mut projected = vec![0.; self.plain.len()];
        if related && peak > 0. {
            for axis in &self.axes {
                let coeff: f64 = axis.iter().zip(&direct).map(|(a, b)| a * b).sum();
                for (v, w) in projected.iter_mut().zip(axis) {
                    *v += coeff * w
                }
            }
        }
        let mut hits = Vec::new();
        for (i, text) in self.plain.iter().enumerate() {
            let value = direct[i] * 0.7 + projected[i].max(0.) * 0.3;
            let (kind, score) = if text.contains(&q) {
                (Match::Exact, 2. + value)
            } else if related && direct[i] >= 0.015 {
                (Match::SharedWords, value)
            } else if related && projected[i] >= 0.04_f64.max(peak * 0.12) && direct[i] <= 1e-12 {
                (Match::Related, value)
            } else {
                continue;
            };
            hits.push(Hit {
                index: i,
                kind,
                score,
            })
        }
        hits.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.index.cmp(&b.index)));
        Ok(hits)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn literal_lookup_does_not_infer_and_approximation_distinguishes_shared_from_indirect() {
        let docs = [
            "蓝鲸  海峡 海洋 珊瑚 珊瑚 （鲸类）",
            "海洋 珊瑚 海峡 海洋 珊瑚 海峡",
            "松树 雪山 读书会",
            "雪山 白雪 读书会",
        ]
        .map(str::to_owned);
        let db = Index::build(&docs, || false).unwrap();
        assert_eq!(db.dimensions(), 2);
        let literal = db.search("蓝鲸", false).unwrap();
        assert_eq!(literal.len(), 1);
        assert_eq!(literal[0].kind, Match::Exact);
        let related = db.search("蓝鲸", true).unwrap();
        assert_eq!(
            related
                .iter()
                .map(|v| (v.index, v.kind))
                .collect::<Vec<_>>(),
            vec![(0, Match::Exact), (1, Match::Related)]
        );
        let shared = db.search("珊瑚群岛", true).unwrap();
        assert!(
            shared
                .iter()
                .any(|h| h.index == 1 && h.kind == Match::SharedWords)
        );
        assert!(db.search("建筑", true).unwrap().is_empty());
        for axis in &db.axes {
            let norm = axis.iter().map(|v| v * v).sum::<f64>();
            assert!((norm - 1.).abs() < 1e-8);
        }
    }
    #[test]
    fn shared_browser_prefix_does_not_group_unrelated_notes() {
        let docs = [
            "网页选段 · 鲸类观察\n蓝鲸 海峡 海洋 珊瑚 珊瑚 鲸类",
            "网页选段 · 珊瑚礁\n海洋 珊瑚 海峡 海洋 珊瑚 海峡",
            "网页选段 · 山林\n松树 雪山 读书会 白雪 覆雪",
        ]
        .map(str::to_owned);
        let db = Index::build(&docs, || false).unwrap();
        let results = db.search("蓝鲸", true).unwrap();
        assert_eq!(
            results
                .iter()
                .map(|h| (h.index, h.kind))
                .collect::<Vec<_>>(),
            vec![(0, Match::Exact), (1, Match::Related)]
        );
    }
    #[test]
    fn cancel_rebuild_and_remove_leave_no_external_or_previous_dictionary() {
        let docs = vec!["Westlake\n  Library".to_owned(), "city gardens".to_owned()];
        assert!(Index::build(&docs, || true).is_err());
        let ticks = std::cell::Cell::new(0);
        assert!(
            Index::build(&docs, || {
                ticks.set(ticks.get() + 1);
                ticks.get() >= 4
            })
            .is_err()
        );
        let db = Index::build(&docs, || false).unwrap();
        assert_eq!(db.search("WESTLAKE library", false).unwrap().len(), 1);
        drop(db);
        let db = Index::build(&docs[1..], || false).unwrap();
        assert!(db.search("westlake", true).unwrap().is_empty());
        assert_eq!(db.dimensions(), 0);
        assert!(db.search("", true).is_err());
        assert!(db.search("  ", false).is_err());
        assert!(db.search(&"山".repeat(MAX_QUERY + 1), true).is_err());
    }
    #[test]
    fn bounded_prefix_limit_and_empty_vectors() {
        assert!(Index::build(&[], || false).is_err());
        assert!(Index::build(&vec!["中文".into(); MAX_RECORDS + 1], || false).is_err());
        let db = Index::build(
            &["雪".repeat(MAX_CHARS) + "雪后", String::from(" +++ ")],
            || false,
        )
        .unwrap();
        assert!(db.search("雪后", false).unwrap().is_empty());
        assert_eq!(db.search("+++", true).unwrap()[0].index, 1);
        assert!(db.search("风", true).unwrap().is_empty());
        let db = Index::build(&vec!["海洋 A".into(); MAX_RECORDS], || false).unwrap();
        assert_eq!(db.search("海洋", true).unwrap().len(), MAX_RECORDS);
        assert_eq!(db.dimensions(), 1);
    }
}
