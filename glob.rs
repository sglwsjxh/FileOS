use crate::error::DiskError;
use crate::fs::FileOs;

pub fn on(p: &str) -> bool {
    p.contains('*') || p.contains('?')
}

pub fn hit(name: &str, pat: &str) -> bool {
    let n: Vec<char> = name.chars().collect();
    let p: Vec<char> = pat.chars().collect();
    fn go(n: &[char], p: &[char]) -> bool {
        match p.first() {
            None => n.is_empty(),
            Some('*') => (0..=n.len()).any(|i| go(&n[i..], &p[1..])),
            Some('?') => !n.is_empty() && go(&n[1..], &p[1..]),
            Some(c) => n.first() == Some(c) && go(&n[1..], &p[1..]),
        }
    }
    go(&n, &p)
}

pub fn expand(fos: &mut FileOs, pat: &str) -> Result<Vec<String>, DiskError> {
    if !on(pat) {
        return Ok(vec![pat.to_string()]);
    }
    let (dirp, seg) = match pat.rfind('/') {
        Some(i) => (&pat[..i], &pat[i + 1..]),
        None => ("", pat),
    };
    let dir = if dirp.is_empty() { None } else { Some(dirp) };
    let ents = fos.list(dir)?;
    let mut out = Vec::new();
    for e in ents {
        let name = e.name_str();
        if name.starts_with('.') && !seg.starts_with('.') {
            continue;
        }
        if hit(&name, seg) {
            out.push(match dir {
                Some(d) => format!("{d}/{name}"),
                None => name,
            });
        }
    }
    out.sort();
    if out.is_empty() {
        return Err(DiskError::NotFound);
    }
    Ok(out)
}
