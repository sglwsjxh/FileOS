use std::io::{self, BufRead, IsTerminal, Write};

#[path = "src/dirent.rs"]
pub(crate) mod dirent;
#[path = "src/disk.rs"]
pub(crate) mod disk;
#[path = "src/error.rs"]
pub(crate) mod error;
#[path = "src/fat.rs"]
pub(crate) mod fat;
#[path = "flags.rs"]
pub(crate) mod flags;
#[path = "fs.rs"]
pub(crate) mod fs;
#[path = "glob.rs"]
pub(crate) mod glob;
#[path = "src/superblock.rs"]
pub(crate) mod superblock;

use error::DiskError;
use fs::{FileOs, OFlag};

fn main() {
    let img = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "disk.img".to_string());
    let p = std::path::PathBuf::from(&img);
    let term = io::stdin().is_terminal();
    let mut fos = match FileOs::mount(&p) {
        Ok(f) => {
            println!("已挂载 {}", p.display());
            Some(f)
        }
        Err(e) => {
            println!("镜像不可用: {e}");
            println!("输入 format 创建新盘, 或 exit 退出");
            None
        }
    };
    loop {
        if term {
            match &fos {
                Some(f) => print!("fileos{}> ", f.cwd()),
                None => print!("fileos> "),
            }
            let _ = io::stdout().flush();
        }
        let mut ln = String::new();
        if io::stdin().lock().read_line(&mut ln).unwrap_or(0) == 0 {
            break;
        }
        let mut alive = true;
        for seg in ln.split(';') {
            if !alive {
                break;
            }
            let pipes: Vec<Vec<&str>> = seg
                .split('|')
                .map(|s| s.split_whitespace().collect::<Vec<&str>>())
                .filter(|t| !t.is_empty())
                .collect();
            if pipes.is_empty() {
                continue;
            }
            let mut feed: Option<String> = None;
            for (i, toks) in pipes.iter().enumerate() {
                let mid = i + 1 < pipes.len();
                match &mut fos {
                    Some(f) => {
                        let (out, cont) = exec(f, toks, feed.as_deref(), mid);
                        if mid {
                            feed = Some(out);
                        } else if !out.is_empty() {
                            println!("{out}");
                        }
                        alive = cont;
                    }
                    None => {
                        feed = None;
                        match toks[0] {
                            "format" => match FileOs::format(&p) {
                                Ok(nf) => {
                                    println!("格式化完成");
                                    fos = Some(nf);
                                }
                                Err(e) => eprintln!("format 失败: {e}"),
                            },
                            "exit" => alive = false,
                            "help" => help(),
                            "cls" | "clear" => clear(),
                            _ => eprintln!("未挂载, 仅支持 format/exit/help/cls"),
                        }
                    }
                }
                if !alive {
                    break;
                }
            }
        }
        if !alive {
            break;
        }
    }
    if let Some(f) = &mut fos
        && let Err(e) = f.flush()
    {
        eprintln!("flush 失败: {e}");
    }
    println!("再见");
}

fn pipe_ok(cmd: &str) -> bool {
    matches!(cmd, "dir" | "ls" | "pwd" | "df" | "grep" | "wc")
}

fn exec(fos: &mut FileOs, toks: &[&str], feed: Option<&str>, mid: bool) -> (String, bool) {
    if mid && !pipe_ok(toks[0]) {
        eprintln!("{} 不支持在管道中使用", toks[0]);
        return (String::new(), true);
    }
    match toks[0] {
        "format" => match FileOs::format(&fos.image_path) {
            Ok(nf) => *fos = nf,
            Err(e) => eprintln!("format 失败: {e}"),
        },
        "mkdir" => {
            let fl = flags::parse(&toks[1..]);
            if fl.args.is_empty() {
                eprintln!("用法: mkdir <path>");
            } else {
                for p in &fl.args {
                    if let Err(e) = fos.mkdir(p) {
                        eprintln!("mkdir 失败: {e}");
                    }
                }
            }
        }
        "dir" | "ls" => {
            let fl = flags::parse(&toks[1..]);
            let p = fl.args.first().map(|s| s.as_str());
            match fos.list(p) {
                Ok(ents) => {
                    let mut out = String::new();
                    for e in &ents {
                        if e.is_hidden() && !flags::has(&fl, 'a') {
                            continue;
                        }
                        let tag = if e.is_dir() { "[dir]" } else { "[file]" };
                        out.push_str(&format!("{tag:<6}{:<24}{:>10}\n", e.name_str(), e.size));
                    }
                    return (out.trim_end().to_string(), true);
                }
                Err(e) => eprintln!("ls 失败: {e}"),
            }
        }
        "cd" => {
            if let Some(p) = toks.get(1) {
                if let Err(e) = fos.cd(p) {
                    eprintln!("cd 失败: {e}");
                }
            } else {
                eprintln!("用法: cd <path>");
            }
        }
        "pwd" => return (fos.cwd().to_string(), true),
        "create" => {
            if let Some(p) = toks.get(1) {
                if let Err(e) = fos.create(p) {
                    eprintln!("create 失败: {e}");
                }
            } else {
                eprintln!("用法: create <path>");
            }
        }
        "rm" => {
            let fl = flags::parse(&toks[1..]);
            if fl.args.is_empty() {
                eprintln!("用法: rm [-rf] <path>");
            } else {
                let rec = flags::has(&fl, 'r');
                let force = flags::has(&fl, 'f');
                for p in &fl.args {
                    let ps = match glob::expand(fos, p) {
                        Ok(ps) => ps,
                        Err(DiskError::NotFound) if force => continue,
                        Err(e) => {
                            eprintln!("rm: {p}: {e}");
                            continue;
                        }
                    };
                    for pp in &ps {
                        if let Err(e) = fos.rm(pp, rec)
                            && !(force && matches!(e, DiskError::NotFound))
                        {
                            eprintln!("rm: {pp}: {e}");
                        }
                    }
                }
            }
        }
        "open" => {
            let fl = flags::parse(&toks[1..]);
            if fl.args.len() != 1 {
                eprintln!("用法: open <-rwac...> <path>");
            } else {
                let of = OFlag {
                    r: flags::has(&fl, 'r'),
                    w: flags::has(&fl, 'w'),
                    a: flags::has(&fl, 'a'),
                    c: flags::has(&fl, 'c'),
                };
                match fos.open(&fl.args[0], of) {
                    Ok(fd) => return (format!("fd = {fd}"), true),
                    Err(e) => eprintln!("open 失败: {e}"),
                }
            }
        }
        "close" => {
            if let Some(fd) = toks.get(1).and_then(|s| s.parse().ok()) {
                if let Err(e) = fos.close(fd) {
                    eprintln!("close 失败: {e}");
                }
            } else {
                eprintln!("用法: close <fd>");
            }
        }
        "read" => {
            if let (Some(fd), Some(len)) = (
                toks.get(1).and_then(|s| s.parse().ok()),
                toks.get(2).and_then(|s| s.parse().ok()),
            ) {
                match fos.read(fd, len) {
                    Ok(data) => {
                        return (String::from_utf8_lossy(&data).trim_end().to_string(), true);
                    }
                    Err(e) => eprintln!("read 失败: {e}"),
                }
            } else {
                eprintln!("用法: read <fd> <len>");
            }
        }
        "write" => {
            if toks.len() < 3 {
                eprintln!("用法: write <fd> <text>");
            } else if let Ok(fd) = toks[1].parse::<usize>() {
                let text = toks[2..].join(" ");
                match fos.write(fd, text.as_bytes()) {
                    Ok(n) => return (format!("写入 {n} 字节"), true),
                    Err(e) => eprintln!("write 失败: {e}"),
                }
            } else {
                eprintln!("fd 须为数字");
            }
        }
        "df" => match fos.df() {
            Ok(info) => {
                return (
                    format!(
                        "total: {} blocks, free: {}, used: {}",
                        info.total_blocks, info.free_blocks, info.used_blocks
                    ),
                    true,
                );
            }
            Err(e) => eprintln!("df 失败: {e}"),
        },
        "grep" => {
            let fl = flags::parse(&toks[1..]);
            match fl.args.first() {
                Some(pat) => {
                    let text = feed.unwrap_or("");
                    let out = text
                        .lines()
                        .filter(|l| l.contains(pat.as_str()))
                        .collect::<Vec<&str>>()
                        .join("\n");
                    return (out, true);
                }
                None => eprintln!("用法: grep <pattern>"),
            }
        }
        "wc" => {
            let text = feed.unwrap_or("");
            return (
                format!("{} 行, {} 字节", text.lines().count(), text.len()),
                true,
            );
        }
        "exit" => return (String::new(), false),
        "help" => help(),
        "cls" | "clear" => clear(),
        _ => eprintln!("未知命令: {}, 输入 help 查看用法", toks[0]),
    }
    (String::new(), true)
}

fn help() {
    println!("可用命令:");
    println!("  format                重新格式化当前镜像");
    println!("  mkdir <path>          创建目录");
    println!("  ls [-a] [path]        列出目录内容, 别名 dir, -a 含隐藏项");
    println!("  cd <path>             切换当前目录");
    println!("  pwd                   显示当前目录");
    println!("  rm [-rf] <path>       删除文件, -r 递归删目录, -f 不存在不报错");
    println!("  create <path>         创建空文件");
    println!("  open [-rwac] <path>   打开文件返回 fd, -w 截断 -a 追加 -c 不存在则建");
    println!("  close <fd>            关闭文件");
    println!("  read <fd> <len>       从游标读取字节");
    println!("  write <fd> <text>     在游标处写入文本");
    println!("  df                    显示磁盘用量");
    println!("  grep <pattern>        按行过滤管道输入");
    println!("  wc                    统计管道输入行数与字节数");
    println!("  cls                   清屏, 别名 clear");
    println!("  exit                  保存并退出");
}

fn clear() {
    if cfg!(windows) {
        let _ = std::process::Command::new("cmd")
            .args(["/c", "cls"])
            .status();
    } else {
        print!("\x1b[2J\x1b[H");
        let _ = io::stdout().flush();
    }
}
