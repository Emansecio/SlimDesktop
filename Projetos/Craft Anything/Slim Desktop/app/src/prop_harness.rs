//! Harness determinístico de testes baseados em propriedade (zero dependências externas).

use std::fmt::Debug;

const DEFAULT_SEED: u64 = 0x511A_DE5C_70B0_2026;

/// Todos os 71 bugs corrigidos (70 do loop de caça + B71-BUNDLE do instalador macOS).
pub const FIXED_BUG_IDS: &[&str] = &[
    "R1-Z4-1",
    "R1-Z5-1",
    "R1-Z6-1",
    "R2-Z1-1",
    "R2-Z1-2",
    "R2-Z1-3",
    "R2-Z2-1",
    "R2-Z2-2",
    "R2-Z3-1",
    "R2-Z3-2",
    "R2-Z6-1",
    "R2-Z6-2",
    "R2-Z6-3",
    "R2-Z6-4",
    "R3-Z1-1",
    "R3-Z1-2",
    "R3-Z1-4",
    "R3-Z3-1",
    "R3-Z3-2",
    "R3-Z4-1",
    "R3-Z4-2",
    "R3-Z4-3",
    "R3-Z5-1",
    "R3-Z5-2",
    "R3-Z5-3",
    "R3-Z6-1",
    "R3-Z6-2",
    "R3-Z6-3",
    "R4-Z1-1",
    "R4-Z1-2",
    "R4-Z2-1",
    "R4-Z4-1",
    "R4-Z5-1",
    "R4-Z5-2",
    "R4-Z6-1",
    "R4-Z6-2",
    "R5-Z2-1",
    "R5-Z2-2",
    "R5-Z4-1",
    "R5-Z4-2",
    "R5-Z4-3",
    "R5-Z5-2",
    "R5-Z5-3",
    "R5-Z6-1",
    "R6-Z2-1",
    "R6-Z2-2",
    "R6-Z4-1",
    "R6-Z4-2",
    "R6-Z5-1",
    "R6-Z6-1",
    "R6-Z6-2",
    "R7-Z2-1",
    "R7-Z2-2",
    "R7-Z2-3",
    "R8-Z2-1",
    "R8-Z2-2",
    "R8-Z5-1",
    "R8-Z6-1",
    "R8-Z6-2",
    "R8-Z6-3",
    "R9-Z2-1",
    "R9-Z2-2",
    "R9-Z6-1",
    "R9-Z6-2",
    "R9-Z6-3",
    "R10-Z2-1",
    "R10-Z2-2",
    "R10-Z2-3",
    "R10-Z4-1",
    "R10-Z6-1",
    "B71-BUNDLE",
];

#[derive(Clone, Debug)]
pub struct PropRng(u64);

impl PropRng {
    pub fn from_env(name: &str) -> (Self, u64) {
        let base = std::env::var("SLIM_PROP_SEED")
            .ok()
            .and_then(|v| {
                let s = v.trim();
                s.strip_prefix("0x")
                    .and_then(|h| u64::from_str_radix(h, 16).ok())
                    .or_else(|| s.parse::<u64>().ok())
            })
            .unwrap_or(DEFAULT_SEED);
        let mut h = 0xcbf29ce484222325u64 ^ base;
        for b in name.as_bytes() {
            h ^= *b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        (Self(h | 1), base)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        z ^ (z >> 31)
    }

    pub fn usize(&mut self, max_excl: usize) -> usize {
        if max_excl <= 1 {
            return 0;
        }
        (self.next_u64() as usize) % max_excl
    }

    pub fn range(&mut self, lo: usize, hi_incl: usize) -> usize {
        if lo >= hi_incl {
            return lo;
        }
        lo + self.usize(hi_incl - lo + 1)
    }

    pub fn bool(&mut self) -> bool {
        (self.next_u64() & 1) == 1
    }

    pub fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.usize(items.len())]
    }

    pub fn ascii_str(&mut self, max_len: usize) -> String {
        const CHARS: &[u8] =
            b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_-./: @#!?\t ";
        let len = self.usize(max_len.saturating_add(1));
        (0..len).map(|_| *self.pick(CHARS) as char).collect()
    }

    pub fn ident(&mut self, max_len: usize) -> String {
        const FIRST: &[u8] = b"abcdefghijklmnopqrstuvwxyz";
        const REST: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789_-";
        let len = self.range(1, max_len.max(1));
        let mut out = String::with_capacity(len);
        out.push(*self.pick(FIRST) as char);
        for _ in 1..len {
            out.push(*self.pick(REST) as char);
        }
        out
    }

    pub fn utf8_str(&mut self, max_len: usize) -> String {
        const FRAGS: &[&str] = &[
            "a", "Z", "0", "_", "-", " ", "\t", "\n", "\r\n", "\0", "á", "é", "ç", "ã", "ô", "İ",
            "ß", "🚀", "🔧", "中",
        ];
        let count = self.usize(max_len.saturating_add(1));
        let mut out = String::new();
        for _ in 0..count {
            out.push_str(self.pick(FRAGS));
        }
        out
    }

    pub fn rel_path(&mut self, max_depth: usize) -> String {
        let depth = self.range(1, max_depth.max(1));
        let mut parts = Vec::with_capacity(depth);
        for i in 0..depth {
            let mut seg = self.ident(8);
            if i + 1 == depth {
                seg.push_str(self.pick(&[".rs", ".md", ".json", ".txt", ""]));
            }
            parts.push(seg);
        }
        parts.join("/")
    }

    pub fn permutation(&mut self, n: usize) -> Vec<usize> {
        let mut v: Vec<usize> = (0..n).collect();
        for i in (1..n).rev() {
            let j = self.usize(i + 1);
            v.swap(i, j);
        }
        v
    }

    pub fn vec_of<T>(
        &mut self,
        min: usize,
        max: usize,
        mut f: impl FnMut(&mut Self) -> T,
    ) -> Vec<T> {
        let len = self.range(min, max.max(min));
        (0..len).map(|_| f(self)).collect()
    }
}

pub fn shrink_vec<T: Clone>(v: &[T]) -> Vec<Vec<T>> {
    let mut out = Vec::new();
    if v.is_empty() {
        return out;
    }
    if v.len() > 1 {
        out.push(v[..v.len() / 2].to_vec());
        out.push(v[v.len() / 2..].to_vec());
    }
    for i in 0..v.len().min(8) {
        let mut without = Vec::with_capacity(v.len() - 1);
        without.extend_from_slice(&v[..i]);
        without.extend_from_slice(&v[i + 1..]);
        out.push(without);
    }
    out
}

pub fn shrink_string(s: &str) -> Vec<String> {
    let chars: Vec<char> = s.chars().collect();
    shrink_vec(&chars)
        .into_iter()
        .map(|c| c.into_iter().collect())
        .collect()
}

pub fn check<T, G, S, F>(name: &str, cases: usize, mut make: G, mut shrink: S, mut prop: F)
where
    T: Debug,
    G: FnMut(&mut PropRng) -> T,
    S: FnMut(&T) -> Vec<T>,
    F: FnMut(&T) -> Result<(), String>,
{
    let (mut rng, base_seed) = PropRng::from_env(name);
    for case in 0..cases {
        let input = make(&mut rng);
        if let Err(mut err) = prop(&input) {
            let mut best = input;
            for _ in 0..64 {
                let mut improved = false;
                for cand in shrink(&best) {
                    if let Err(cand_err) = prop(&cand) {
                        best = cand;
                        err = cand_err;
                        improved = true;
                        break;
                    }
                }
                if !improved {
                    break;
                }
            }
            panic!(
                "property `{name}` falsified (seed=0x{base_seed:016x}, case={case}/{cases}):\nerror: {err}\nminimal input: {best:#?}"
            );
        }
    }
}

pub fn check_no_shrink<T, G, F>(name: &str, cases: usize, make: G, prop: F)
where
    T: Debug,
    G: FnMut(&mut PropRng) -> T,
    F: FnMut(&T) -> Result<(), String>,
{
    check(name, cases, make, |_| Vec::new(), prop);
}

#[test]
fn prop_harness_generators_and_shrinkers_work() {
    assert_eq!(FIXED_BUG_IDS.len(), 71);
    check(
        "harness_smoke",
        16,
        |r| {
            let s = r.utf8_str(6);
            let a = r.ascii_str(6);
            let id = r.ident(6);
            let p = r.rel_path(3);
            let perm = r.permutation(5);
            let v = r.vec_of(1, 4, |rng| rng.range(1, 9));
            let b = r.bool();
            (s, a, id, p, perm, v, b)
        },
        |(s, a, id, p, perm, v, b)| {
            shrink_string(s)
                .into_iter()
                .take(1)
                .map(|ns| {
                    (
                        ns,
                        a.clone(),
                        id.clone(),
                        p.clone(),
                        perm.clone(),
                        v.clone(),
                        *b,
                    )
                })
                .chain(shrink_vec(v).into_iter().take(1).map(|nv| {
                    (
                        s.clone(),
                        a.clone(),
                        id.clone(),
                        p.clone(),
                        perm.clone(),
                        nv,
                        *b,
                    )
                }))
                .collect()
        },
        |(s, a, id, p, perm, v, _)| {
            let _ = (s.len(), a.len());
            if id.is_empty() || p.is_empty() || v.is_empty() || perm.len() != 5 {
                return Err("generator produced invalid shape".into());
            }
            Ok(())
        },
    );
    check_no_shrink(
        "harness_no_shrink",
        8,
        |r| r.usize(10),
        |n| (*n < 10).then_some(()).ok_or_else(|| "oob".into()),
    );
}

#[test]
fn prop_all_71_bugs_have_property_tests() {
    use std::collections::HashSet;
    use std::path::{Path, PathBuf};

    fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
        let entries = std::fs::read_dir(dir)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", dir.display()));
        for entry in entries {
            let path = entry.expect("dir entry").path();
            if path.is_dir() {
                collect_rs_files(&path, out);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                out.push(path);
            }
        }
    }

    assert_eq!(FIXED_BUG_IDS.len(), 71, "expected 71 fixed bug IDs");
    let unique: HashSet<&str> = FIXED_BUG_IDS.iter().copied().collect();
    assert_eq!(unique.len(), 71, "duplicate IDs in FIXED_BUG_IDS");

    let src_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    collect_rs_files(&src_dir, &mut files);

    let mut fn_names = Vec::new();
    for path in files {
        let content = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
        for line in content.lines() {
            let trimmed = line.trim_start();
            let rest = trimmed
                .strip_prefix("pub fn ")
                .or_else(|| trimmed.strip_prefix("fn "));
            if let Some(after_fn) = rest {
                let name: String = after_fn
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                if name.starts_with("prop_") {
                    fn_names.push(name);
                }
            }
        }
    }

    let mut missing = Vec::new();
    for &bug_id in FIXED_BUG_IDS {
        let prefix = format!("prop_{}", bug_id.to_ascii_lowercase().replace('-', "_"));
        let found = fn_names
            .iter()
            .any(|name| name == &prefix || name.starts_with(&format!("{prefix}_")));
        if !found {
            missing.push(format!("{bug_id} (expected fn {prefix}_...)"));
        }
    }
    assert!(
        missing.is_empty(),
        "missing property tests for {} bug IDs:\n{}",
        missing.len(),
        missing.join("\n")
    );
}
