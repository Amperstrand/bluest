//! The listening peer. Linux, on `bluer` — bluest has no listening side.
//!
//! ```text
//! l2cap-sink [--psm N] [--stall SECS] [--read-every MS]
//! ```
//!
//! Binds an LE L2CAP listener on the adapter, prints `LISTENING <psm>`, accepts
//! one channel, reads this rig's header and then exactly the payload it names,
//! and answers with one line: `OK <length> <hash>`, or `SHORT <got> <hash>`
//! when the channel ended before the last byte. `--stall` is the number of
//! seconds the sink waits *before* it reads anything: with it, the pump's
//! writes meet a link that is not draining — the state in which a sender's
//! handling of a stream that accepts only part of a write becomes visible.
//! `--read-every` is a pause after each 16 KiB read, a link that drains
//! *slowly* rather than not at all: the state in which the size of the
//! sender's buffering (its pipe) shows — a big pipe lets the writer finish
//! at once, a small one paces it by the link.
//!
//! The Mac finds this adapter by its advertised name: run `linux-advertise.sh`
//! beside it, which makes the adapter connectable under the name the pump
//! looks for (`l2cap-sink`).

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("l2cap-sink runs on Linux: it is the peer the Mac connects to.");
}

#[cfg(target_os = "linux")]
use std::process::ExitCode;

#[cfg(target_os = "linux")]
fn main() -> ExitCode {
    use std::time::{Duration, Instant};

    use bluer::l2cap::{SocketAddr, StreamListener};
    use bluer::{Address, AddressType, Session};
    use bluest_l2cap_rig::{arg_u64, header_len, Fnv1a, HEADER_LEN};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    async fn run() -> Result<u8, Box<dyn std::error::Error>> {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let psm = u16::try_from(arg_u64(&args, "psm", 0x81)?)?;
        let stall = arg_u64(&args, "stall", 0)?;
        let read_every_ms = arg_u64(&args, "read-every", 0)?;
        let pace = if read_every_ms > 0 {
            eprintln!("PACE: a {read_every_ms}ms pause after every 16 KiB read");
            Some(Duration::from_millis(read_every_ms))
        } else {
            None
        };

        let listener = StreamListener::bind(SocketAddr::new(Address::any(), AddressType::LePublic, psm)).await?;
        let local = listener.as_ref().local_addr()?;
        let session = Session::new().await?;
        let adapter = session.default_adapter().await?;
        println!(
            "LISTENING psm {:#x} ({}) adapter {} ({:?})",
            local.psm,
            local.psm,
            adapter.address().await?,
            adapter.address_type().await?
        );

        let (mut stream, peer) = listener.accept().await?;
        let started = Instant::now();
        eprintln!("ACCEPTED from {peer:?}");

        let mut head = [0u8; HEADER_LEN];
        stream.read_exact(&mut head).await?;
        let want = header_len(&head).ok_or("the first 16 bytes are not this rig's header")?;
        eprintln!("HEADER: a payload of {want} bytes");

        if stall > 0 {
            eprintln!("STALL: not reading for {stall}s");
            tokio::time::sleep(Duration::from_secs(stall)).await;
        }

        let mut hash = Fnv1a::new();
        let mut got: u64 = 0;
        let mut buf = vec![0u8; 16 * 1024];
        let short = loop {
            if got == want {
                break false;
            }
            let n = stream.read(&mut buf).await?;
            if n == 0 {
                break true;
            }
            hash.write(&buf[..n]);
            got += n as u64;
            if let Some(pause) = pace {
                tokio::time::sleep(pause).await;
            }
        };

        let elapsed = started.elapsed();
        let answer = if short {
            format!("SHORT {got} {:016x}\n", hash.finish())
        } else {
            format!("OK {got} {:016x}\n", hash.finish())
        };
        eprintln!(
            "{} in {elapsed:?} ({:.0} KiB/s)",
            answer.trim(),
            got as f64 / 1024.0 / elapsed.as_secs_f64().max(1e-6)
        );
        stream.write_all(answer.as_bytes()).await?;
        stream.flush().await?;
        tokio::time::sleep(Duration::from_millis(500)).await; // let the line cross before the process goes
        Ok(if short { 1 } else { 0 })
    }

    match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(rt) => match rt.block_on(async { run().await }) {
            Ok(code) => ExitCode::from(code),
            Err(e) => {
                eprintln!("l2cap-sink: {e}");
                ExitCode::from(2)
            }
        },
        Err(e) => {
            eprintln!("l2cap-sink: no runtime: {e}");
            ExitCode::from(2)
        }
    }
}
