pub struct Fl {
    pub fl: Vec<char>,
    pub args: Vec<String>,
    pub num: Option<usize>,
}

pub fn parse(toks: &[&str]) -> Fl {
    let mut r = Fl {
        fl: Vec::new(),
        args: Vec::new(),
        num: None,
    };
    for t in toks {
        if t.len() > 1 && t.starts_with('-') {
            let body = &t[1..];
            if let Ok(n) = body.parse::<usize>() {
                if r.num.is_none() {
                    r.num = Some(n);
                }
            } else {
                r.fl.extend(body.chars());
            }
        } else {
            r.args.push((*t).to_string());
        }
    }
    r
}

pub fn has(f: &Fl, c: char) -> bool {
    f.fl.contains(&c)
}
