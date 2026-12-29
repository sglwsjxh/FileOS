# FileOS

操作系统课程设计课题 2 —— 简单文件系统模拟器。用单个镜像文件模拟磁盘，实现 FAT 式空闲管理、多级目录与文件读写，纯 Rust 标准库，零依赖

## 运行

```sh
cargo run              # 使用默认镜像 disk.img
cargo run -- my.img    # 指定镜像路径
```

首次进入未挂载状态，输入 `format` 创建新盘；已有镜像则自动载回上次内容

## 最短示例

```text
format
mkdir /docs
cd /docs
create a.txt
open a.txt rw
write 0 hello file system
seek 0 0
read 0 17
close 0
exit
```

`exit` 保存退出，下次运行直接 `dir` 即可看到上述内容

## 命令一览

| 命令 | 说明 |
|---|---|
| format | 格式化当前镜像并挂载 |
| mkdir <path> | 创建目录 |
| rmdir <path> | 删除空目录 |
| dir [path] | 列出目录内容 |
| cd <path> | 切换当前目录，支持 `.` 与 `..` |
| create <path> | 创建空文件 |
| delete <path> | 删除文件 |
| open <path> <r\|w\|rw> | 打开文件，返回 fd |
| close <fd> | 关闭文件 |
| read <fd> <len> | 从游标读取字节 |
| write <fd> <text> | 从游标写入文本 |
| seek <fd> <pos> | 移动游标 |
| df | 显示磁盘用量 |
| cls | 清屏 |
| exit | 保存并退出 |
| help | 命令帮助 |

## 磁盘格式

- 镜像 64 MB，块 512 B，共 131072 块
- 布局：超级块 1 块 ｜ FAT 1024 块 ｜ 根目录 64 块 ｜ 数据区
- FAT 表项三合一：`0` 空闲，`0xFFFFFFFF` 文件尾，其余为下一块指针
- 目录项 32 字节定长，多级目录以文件形式存储
- 所有修改在退出时统一落盘，Ctrl+Z 结束输入同样触发保存

## 限制

- 单用户单任务，32 个打开文件槽
- 名称上限 23 字节，超长按 UTF-8 边界截断存储
- 同一文件多次打开各持独立游标，交替写入会互相覆盖
- 子目录删除仅接受空目录
