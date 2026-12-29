use crate::error::DiskError;
use crate::flags::{self, Fl};
use crate::fs::{FileOs, OFlag};

fn ofl(r: bool, w: bool, a: bool, c: bool) -> OFlag {
    OFlag { r, w, a, c }
}

fn read_all(fos: &mut FileOs, p: &str) -> Result<String, DiskError> {
    let fd = fos.open(p, ofl(true, false, false, false))?;
    let mut s = String::new();
    loop {
        let d = fos.read(fd, 512)?;
        if d.is_empty() {
            break;
        }
        s.push_str(&String::from_utf8_lossy(&d));
    }
    fos.close(fd)?;
    Ok(s)
}

pub fn ls(fos: &mut FileOs, fl: &Fl) -> Result<String, DiskError> {
    let p = fl.args.first().map(|s| s.as_str());
    let ents = fos.list(p)?;
    let lon = flags::has(fl, 'l');
    let all = flags::has(fl, 'a');
    let mut out = String::new();
    for e in &ents {
        if e.is_hidden() && !all {
            continue;
        }
        if lon {
            let ty = if e.is_dir() { 'd' } else { '-' };
            let ro = if e.attr & 0b10 != 0 { 'r' } else { '-' };
            out.push_str(&format!(
                "{ty}{ro} {} {:>10} {}\n",
                fmt_ts(e.mtime),
                e.size,
                e.name_str()
            ));
        } else {
            let tag = if e.is_dir() { "[dir]" } else { "[file]" };
            out.push_str(&format!("{tag:<6}{:<24}{:>10}\n", e.name_str(), e.size));
        }
    }
    Ok(out.trim_end().to_string())
}

pub fn echo(fos: &mut FileOs, toks: &[&str]) -> Result<String, DiskError> {
    let mut txt: Vec<&str> = Vec::new();
    let mut op = 0u8;
    let mut tgt = "";
    for t in &toks[1..] {
        if *t == ">" {
            op = 1;
        } else if *t == ">>" {
            op = 2;
        } else if let Some(s) = t.strip_prefix(">>") {
            op = 2;
            tgt = s;
        } else if op == 0 && t.starts_with('>') {
            op = 1;
            tgt = t.strip_prefix('>').unwrap_or(t);
        } else if tgt.is_empty() {
            if op == 0 {
                txt.push(t);
            } else {
                tgt = t;
            }
        }
    }
    let text = txt.join(" ");
    if op == 0 {
        return Ok(text);
    }
    if tgt.is_empty() {
        return Err(DiskError::InvalidArg);
    }
    let fd = fos.open(tgt, ofl(false, op == 1, op == 2, true))?;
    fos.write(fd, format!("{text}\n").as_bytes())?;
    fos.close(fd)?;
    Ok(String::new())
}

pub fn cat(fos: &mut FileOs, fl: &Fl, feed: Option<&str>) -> Result<String, DiskError> {
    let mut out = String::new();
    if fl.args.is_empty() {
        out.push_str(feed.unwrap_or(""));
    }
    for p in &fl.args {
        match crate::glob::expand(fos, p) {
            Ok(ps) => {
                for pp in ps {
                    match read_all(fos, &pp) {
                        Ok(s) => out.push_str(&s),
                        Err(e) => eprintln!("cat: {pp}: {e}"),
                    }
                }
            }
            Err(e) => eprintln!("cat: {p}: {e}"),
        }
    }
    Ok(out.trim_end_matches('\n').to_string())
}

pub fn head(fos: &mut FileOs, fl: &Fl, feed: Option<&str>) -> Result<String, DiskError> {
    let n = fl.num.unwrap_or(10);
    let mut out = String::new();
    if fl.args.is_empty() {
        out.push_str(feed.unwrap_or(""));
    }
    for p in &fl.args {
        let ps = match crate::glob::expand(fos, p) {
            Ok(ps) => ps,
            Err(e) => {
                eprintln!("head: {p}: {e}");
                continue;
            }
        };
        for pp in ps {
            if let Err(e) = read_head(fos, &pp, n, &mut out) {
                eprintln!("head: {pp}: {e}");
            }
        }
    }
    Ok(out.lines().take(n).collect::<Vec<&str>>().join("\n"))
}

fn read_head(fos: &mut FileOs, p: &str, n: usize, out: &mut String) -> Result<(), DiskError> {
    let fd = fos.open(p, ofl(true, false, false, false))?;
    let mut cnt = 0usize;
    loop {
        let d = fos.read(fd, 512)?;
        if d.is_empty() {
            break;
        }
        let s = String::from_utf8_lossy(&d);
        cnt += s.matches('\n').count();
        out.push_str(&s);
        if cnt >= n {
            break;
        }
    }
    fos.close(fd)?;
    Ok(())
}

pub fn tail(fos: &mut FileOs, fl: &Fl, feed: Option<&str>) -> Result<String, DiskError> {
    let n = fl.num.unwrap_or(10);
    let mut lines: std::collections::VecDeque<String> = std::collections::VecDeque::new();
    if fl.args.is_empty() {
        for l in feed.unwrap_or("").lines() {
            if lines.len() == n {
                lines.pop_front();
            }
            lines.push_back(l.to_string());
        }
    }
    for p in &fl.args {
        let ps = match crate::glob::expand(fos, p) {
            Ok(ps) => ps,
            Err(e) => {
                eprintln!("tail: {p}: {e}");
                continue;
            }
        };
        for pp in ps {
            match read_all(fos, &pp) {
                Ok(s) => {
                    for l in s.lines() {
                        if lines.len() == n {
                            lines.pop_front();
                        }
                        lines.push_back(l.to_string());
                    }
                }
                Err(e) => eprintln!("tail: {pp}: {e}"),
            }
        }
    }
    Ok(lines.into_iter().collect::<Vec<_>>().join("\n"))
}

pub fn mkdir_p(fos: &mut FileOs, fl: &Fl) -> Result<(), DiskError> {
    for p in &fl.args {
        if !flags::has(fl, 'p') {
            fos.mkdir(p)?;
            continue;
        }
        let mut cur = String::new();
        for seg in p.split('/') {
            if seg.is_empty() {
                continue;
            }
            cur.push('/');
            cur.push_str(seg);
            match fos.mkdir(&cur) {
                Ok(()) => {}
                Err(DiskError::AlreadyExists) => {}
                Err(e) => return Err(e),
            }
        }
    }
    Ok(())
}

fn fmt_ts(ts: u32) -> String {
    if ts == 0 {
        return "-".to_string();
    }
    let (y, m, d) = civil(ts as i64 / 86400);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}",
        ts % 86400 / 3600,
        ts % 3600 / 60
    )
}

fn civil(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}
