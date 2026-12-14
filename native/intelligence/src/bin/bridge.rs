//! This executable is only a stdio relay. Authorization, framing, the tool
//! allow-list and execution live in the running host. No management HTTP port.
#[cfg(windows)]
mod local {
    use std::{
        env,
        io::{self, BufRead, Read, Write},
        time::{Duration, Instant},
    };
    use tokio::{
        io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
        net::windows::named_pipe::ClientOptions,
        sync::mpsc,
    };
    const INPUT: usize = 256 * 1024;
    const OUTPUT: usize = 2 * 1024 * 1024;
    const HELP: &str = "用法  zhi-bridge --instance <32 位实例标识> mcp | cli\n在智浏览器本机协作面板启用连接。仅从标准输入读取逐行 JSON。关闭输入时撤销授权并取消未完成的操作。";

    pub fn main() -> Result<(), String> {
        let args = env::args_os()
            .skip(1)
            .map(|raw| raw.into_string().map_err(|_| HELP.to_owned()))
            .collect::<Result<Vec<_>, _>>()?;
        if args.as_slice() == ["--version"] {
            println!("zhi-bridge {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        if args.as_slice() == ["--help"] {
            println!("{HELP}");
            return Ok(());
        }
        if args.len() != 3
            || args[0] != "--instance"
            || args[1].len() != 32
            || !args[1].bytes().all(|b| b.is_ascii_hexdigit())
            || !matches!(args[2].as_str(), "mcp" | "cli")
        {
            return Err(HELP.into());
        }
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| "无法初始化本机适配器")?;
        rt.block_on(connect(&args[1], &args[2]))
    }

    async fn connect(instance: &str, mode: &str) -> Result<(), String> {
        let path = format!(r"\\.\pipe\zhi-browser-5-{}", instance.to_ascii_lowercase());
        let begin = Instant::now();
        let mut pipe = loop {
            match ClientOptions::new().open(&path) {
                Ok(pipe) => break pipe,
                Err(e)
                    if e.raw_os_error() == Some(231)
                        && begin.elapsed() < Duration::from_secs(3) =>
                {
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
                Err(_) => return Err("无法连接此实例，请检查本机协作开关及实例标识".into()),
            }
        };
        let hello = format!("{{\"kind\":\"connect\",\"version\":1,\"mode\":\"{mode}\"}}\n");
        pipe.write_all(hello.as_bytes())
            .await
            .map_err(|_| "无法连接浏览器")?;
        let (tx, mut rx) = mpsc::channel(8);
        std::thread::Builder::new()
            .name("zhi-stdio".into())
            .spawn(move || {
                let mut input = io::stdin().lock();
                loop {
                    let mut data = Vec::new();
                    let Ok(size) = input
                        .by_ref()
                        .take((INPUT + 1) as u64)
                        .read_until(b'\n', &mut data)
                    else {
                        break;
                    };
                    if size == 0 {
                        break;
                    }
                    if size > INPUT {
                        eprintln!("本机请求超过 256 KiB");
                        break;
                    }
                    if data.contains(&0) {
                        eprintln!("逐行 JSON 不接受未转义的空字符");
                        break;
                    }
                    if !data.ends_with(b"\n") {
                        data.push(b'\n');
                    }
                    if tx.blocking_send(data).is_err() {
                        break;
                    }
                }
            })
            .map_err(|_| "无法读取客户端输入")?;
        let (reader, mut writer) = tokio::io::split(pipe);
        let mut reader = BufReader::new(reader);
        let mut response = Vec::new();
        let mut output = io::stdout().lock();
        let mut pending = 0usize;
        let mut eof = false;
        let mut drain_until = tokio::time::Instant::now();
        loop {
            // read_until is cancellation safe. New input can interrupt waiting
            // for a response, so MCP cancellation is not stuck behind a call.
            let mut limited = (&mut reader).take((OUTPUT + 1 - response.len()) as u64);
            tokio::select! {
                item=rx.recv(), if !eof=>{
                    let Some(data)=item else{
                        if mode=="mcp" || pending==0 {return Ok(());}
                        // Closing CLI stdin must revoke pending work before
                        // draining existing replies. This frame cannot be
                        // emitted by the JSON input path above.
                        writer.write_all(b"\0\n").await.map_err(|_|"本机连接已关闭")?;
                        eof=true;
                        drain_until=tokio::time::Instant::now()+Duration::from_secs(3);
                        continue;
                    };
                    writer.write_all(&data).await.map_err(|_|"本机连接已关闭")?;
                    if mode=="cli"{pending=pending.saturating_add(1);}
                },
                _=tokio::time::sleep_until(drain_until), if eof=>{
                    return Err("本机授权已结束，未能取得所有回执".into());
                },
                read=limited.read_until(b'\n',&mut response)=>{
                    let size=read.map_err(|_|"本机连接中断")?;
                    if size==0{return if pending>0{Err("等待响应时连接中断".into())}else{Ok(())};}
                    if response.len()>OUTPUT || !response.ends_with(b"\n"){return Err("本机返回超出上限或中断".into());}
                    output.write_all(&response).and_then(|_|output.flush()).map_err(|_|"客户端已关闭")?;
                    response.clear();
                    pending=pending.saturating_sub(1);
                    if eof && pending==0{return Ok(());}
                }
            }
        }
    }
}

fn main() {
    #[cfg(windows)]
    if let Err(error) = local::main() {
        eprintln!("{error}");
        std::process::exit(2);
    }
    #[cfg(not(windows))]
    {
        eprintln!("此版本仅支持 Windows x64 本机协作");
        std::process::exit(2);
    }
}
