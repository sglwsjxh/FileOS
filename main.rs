use std::io::{self, BufRead, IsTerminal, Write};

#[path = "src/dirent.rs"]
pub(crate) mod dirent;
#[path = "src/disk.rs"]
pub(crate) mod disk;
#[path = "src/error.rs"]
pub(crate) mod error;
#[path = "src/fat.rs"]
pub(crate) mod fat;
#[path = "fs.rs"]
pub(crate) mod fs;
#[path = "src/superblock.rs"]
pub(crate) mod superblock;

use fs::{FileOs, OpenMode};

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
        let toks: Vec<&str> = ln.split_whitespace().collect();
        if toks.is_empty() {
            continue;
        }
        match &mut fos {
            Some(f) => {
                if !exec(f, &toks) {
                    break;
                }
            }
            None => match toks[0] {
                "format" => match FileOs::format(&p) {
                    Ok(f) => {
                        println!("格式化完成");
                        fos = Some(f);
                    }
                    Err(e) => eprintln!("format 失败: {e}"),
                },
                "exit" => break,
                "help" => help(),
                "cls" | "clear" => clear(),
                _ => eprintln!("未挂载, 仅支持 format/exit/help/cls"),
            },
        }
    }
    if let Some(f) = &mut fos
        && let Err(e) = f.flush()
    {
        eprintln!("flush 失败: {e}");
    }
    println!("再见");
}

fn exec(fos: &mut FileOs, toks: &[&str]) -> bool {
    match toks[0] {
        "format" => match FileOs::format(&fos.image_path) {
            Ok(nf) => *fos = nf,
            Err(e) => eprintln!("format 失败: {e}"),
        },
        "mkdir" => {
            if let Some(p) = toks.get(1) {
                if let Err(e) = fos.mkdir(p) {
                    eprintln!("mkdir 失败: {e}");
                }
            } else {
                eprintln!("用法: mkdir <path>");
            }
        }
        "rmdir" => {
            if let Some(p) = toks.get(1) {
                if let Err(e) = fos.rmdir(p) {
                    eprintln!("rmdir 失败: {e}");
                }
            } else {
                eprintln!("用法: rmdir <path>");
            }
        }
        "dir" | "ls" => match fos.list(toks.get(1).copied()) {
            Ok(ents) => {
                for e in &ents {
                    let tag = if e.is_dir() { "[dir]" } else { "[file]" };
                    println!("{tag:<6}{:<24}{:>10}", e.name_str(), e.size);
                }
            }
            Err(e) => eprintln!("dir 失败: {e}"),
        },
        "cd" => {
            if let Some(p) = toks.get(1) {
                if let Err(e) = fos.cd(p) {
                    eprintln!("cd 失败: {e}");
                }
            } else {
                eprintln!("用法: cd <path>");
            }
        }
        "create" => {
            if let Some(p) = toks.get(1) {
                if let Err(e) = fos.create(p) {
                    eprintln!("create 失败: {e}");
                }
            } else {
                eprintln!("用法: create <path>");
            }
        }
        "delete" => {
            if let Some(p) = toks.get(1) {
                if let Err(e) = fos.delete(p) {
                    eprintln!("delete 失败: {e}");
                }
            } else {
                eprintln!("用法: delete <path>");
            }
        }
        "open" => {
            if toks.len() < 3 {
                eprintln!("用法: open <path> <r|w|rw>");
            } else {
                let mode = match toks[2] {
                    "r" => OpenMode::ReadOnly,
                    "w" => OpenMode::WriteOnly,
                    "rw" => OpenMode::ReadWrite,
                    _ => {
                        eprintln!("模式须为 r|w|rw");
                        return true;
                    }
                };
                match fos.open(toks[1], mode) {
                    Ok(fd) => println!("fd = {fd}"),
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
                    Ok(data) => println!("{}", String::from_utf8_lossy(&data)),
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
                    Ok(n) => println!("写入 {n} 字节"),
                    Err(e) => eprintln!("write 失败: {e}"),
                }
            } else {
                eprintln!("fd 须为数字");
            }
        }
        "seek" => {
            if let (Some(fd), Some(pos)) = (
                toks.get(1).and_then(|s| s.parse().ok()),
                toks.get(2).and_then(|s| s.parse().ok()),
            ) {
                if let Err(e) = fos.seek(fd, pos) {
                    eprintln!("seek 失败: {e}");
                }
            } else {
                eprintln!("用法: seek <fd> <pos>");
            }
        }
        "df" => match fos.df() {
            Ok(info) => println!(
                "total: {} blocks, free: {}, used: {}",
                info.total_blocks, info.free_blocks, info.used_blocks
            ),
            Err(e) => eprintln!("df 失败: {e}"),
        },
        "exit" => return false,
        "help" => help(),
        "cls" | "clear" => clear(),
        _ => eprintln!("未知命令: {}, 输入 help 查看用法", toks[0]),
    }
    true
}

fn help() {
    println!("可用命令:");
    println!("  format                重新格式化当前镜像");
    println!("  mkdir <path>          创建目录");
    println!("  rmdir <path>          删除空目录");
    println!("  dir [path]            列出目录内容, 别名 ls");
    println!("  cd <path>             切换当前目录");
    println!("  create <path>         创建空文件");
    println!("  delete <path>         删除文件");
    println!("  open <path> <r|w|rw>  打开文件, 返回 fd");
    println!("  close <fd>            关闭文件");
    println!("  read <fd> <len>       从游标读取字节");
    println!("  write <fd> <text>     在游标处写入文本");
    println!("  seek <fd> <pos>       移动游标");
    println!("  df                    显示磁盘用量");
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
