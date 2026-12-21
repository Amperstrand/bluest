//! The central. macOS, on bluest, under tokio — the shape of program the
//! run-loop fix is for: a command-line tool whose main run loop nobody pumps.
//!
//! ```text
//! l2cap-pump [--name PREFIX] [--psm N] [--bytes N] [--chunk N] [--timeout SECS]
//! ```
//!
//! Scans for a device whose advertised local name starts with `PREFIX`
//! (default `l2cap-sink`), connects, opens an L2CAP channel on `psm`, sends
//! this rig's header and `bytes` payload bytes in `chunk`-sized writes, and
//! reads the sink's one-line answer. It prints the answer, then
//! `PASS: the sink received exactly what was sent` or `FAIL: …`, and says how
//! long the writes took to be *accepted* and how long until the answer came.
//!
//! - **The run-loop fix**: on a tree without it, a tokio tool like this one
//!   connects and then neither sends nor receives — the stream delegates are
//!   scheduled on the main run loop, which nothing runs. The first symptom is
//!   `open_l2cap_channel` or the first write never completing: `--timeout`.
//! - **The partial-write fix**: with `--bytes` well past the pipe
//!   (`4194304` is the default) and a sink that stalls (`--stall` there), a
//!   single `write_maxLength` that accepts only part of a packet loses the
//!   rest: the sink answers `SHORT`, or `OK` with another hash.
//! - **The pipe capacity**: with the sink stalled, the time until the last
//!   `write_all` returns is the time the sender spends buffering: a 1 MiB
//!   pipe absorbs 1 MiB before it applies backpressure, a 32 KiB pipe 32 KiB.

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("l2cap-pump runs on macOS: it is the central that connects to the Linux sink.");
}

#[cfg(target_os = "macos")]
use std::process::ExitCode;

#[cfg(target_os = "macos")]
fn main() -> ExitCode {
    use std::time::{Duration, Instant};

    use bluest::{btuuid, Adapter};
    use bluest_l2cap_rig::{arg, arg_u64, header, payload_byte, Fnv1a};
    use futures_lite::io::{AsyncReadExt, AsyncWriteExt};
    use futures_lite::StreamExt;

    async fn run() -> Result<u8, Box<dyn std::error::Error>> {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let name = arg(&args, "name").unwrap_or_else(|| "l2cap-sink".to_string());
        let psm = u16::try_from(arg_u64(&args, "psm", 0x81)?)?;
        let bytes = arg_u64(&args, "bytes", 4 * 1024 * 1024)?;
        let chunk = usize::try_from(arg_u64(&args, "chunk", 4096)?)?.max(1);
        let timeout_s = arg_u64(&args, "timeout", 120)?;
        let limit = Duration::from_secs(timeout_s);

        let adapter = Adapter::default().await?;
        adapter.wait_available().await?;
        eprintln!("SCANNING for a device whose name starts with '{name}' (bluest identifies devices on macOS by a CoreBluetooth UUID, so the name is the address here)");
        let device = {
            let services = &[btuuid::services::GENERIC_ACCESS];
            let mut scan = adapter.scan(services).await?;
            let deadline = Instant::now() + Duration::from_secs(45);
            loop {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Err("no device with that name advertised in 45s (is the sink's adapter advertising? linux-advertise.sh)".into());
                }
                let adv = tokio::time::timeout(left, scan.next())
                    .await
                    .ok()
                    .flatten()
                    .ok_or("the scan ended")?;
                let named = adv.adv_data.local_name.as_deref().is_some_and(|n| n.starts_with(&name));
                if named {
                    eprintln!("FOUND {:?}", adv.adv_data.local_name);
                    break adv.device;
                }
            }
        };

        eprintln!("CONNECTING");
        tokio::time::timeout(limit, adapter.connect_device(&device)).await??;
        eprintln!("OPENING the L2CAP channel on psm {psm}");
        let channel = tokio::time::timeout(limit, device.open_l2cap_channel(psm, false)).await??;
        let (mut reader, mut writer) = channel.split();

        let mut sent = Fnv1a::new();
        let t0 = Instant::now();
        tokio::time::timeout(limit, writer.write_all(&header(bytes))).await??;
        let mut piece = vec![0u8; chunk];
        let mut off: u64 = 0;
        while off < bytes {
            let n = chunk.min((bytes - off) as usize);
            for (i, b) in piece[..n].iter_mut().enumerate() {
                *b = payload_byte(off + i as u64);
            }
            sent.write(&piece[..n]);
            tokio::time::timeout(limit, writer.write_all(&piece[..n])).await??;
            off += n as u64;
        }
        tokio::time::timeout(limit, writer.flush()).await??;
        let wrote = t0.elapsed();
        eprintln!(
            "SENT {bytes} bytes in {} writes of at most {chunk}: write_all returned after {wrote:?} ({:.0} KiB/s)",
            (bytes as usize).div_ceil(chunk),
            bytes as f64 / 1024.0 / wrote.as_secs_f64().max(1e-6)
        );

        let t1 = Instant::now();
        let mut line = Vec::new();
        let mut one = [0u8; 1];
        loop {
            tokio::time::timeout(limit, reader.read(&mut one)).await??;
            if one[0] == b'\n' {
                break;
            }
            line.push(one[0]);
            if line.len() > 200 {
                return Err("the sink's answer is not a line".into());
            }
        }
        let answered = t1.elapsed();
        let text = String::from_utf8_lossy(&line).trim().to_string();
        let expected = format!("OK {bytes} {:016x}", sent.finish());
        println!("{text}");
        println!("writes accepted in {wrote:?}; the answer came {answered:?} later");
        if text == expected {
            println!("PASS: the sink received exactly what was sent");
            Ok(0)
        } else if text.starts_with("SHORT") {
            println!("FAIL: the channel ended before the last byte — {text} where {expected} was sent");
            Ok(1)
        } else {
            println!("FAIL: {text} where {expected} was sent");
            Ok(1)
        }
    }

    let rt = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("l2cap-pump: no runtime: {e}");
            return ExitCode::from(2);
        }
    };
    match rt.block_on(async { run().await }) {
        Ok(code) => ExitCode::from(code),
        Err(e) => {
            eprintln!("l2cap-pump: {e}");
            ExitCode::from(2)
        }
    }
}
