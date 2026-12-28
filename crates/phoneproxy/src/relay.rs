//! A bounded transparent TCP ingress. Each selected MAC has its own nft
//! redirect port. We never inspect the application's payload or terminate TLS.
//! Counting starts *after* the loopback SOCKS negotiation with Mihomo.
use crate::{
    activity::{self as log, Journal, Meter},
    config::{Config, Result},
    rules, system as sys,
};
use socket2::{Domain, Protocol, Socket, Type};
use std::{
    io,
    net::{IpAddr, SocketAddr},
    pin::Pin,
    sync::{atomic::Ordering::Relaxed, Arc},
    task::{Context, Poll},
    thread,
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf},
    net::{TcpListener, TcpStream, UnixListener},
    sync::{oneshot, Semaphore},
    time::{sleep, timeout},
};

struct Tracked {
    socket: TcpStream,
    meter: Arc<Meter>,
}
impl AsyncRead for Tracked {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        dst: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let start = dst.filled().len();
        let r = Pin::new(&mut self.socket).poll_read(cx, dst);
        if matches!(r, Poll::Ready(Ok(()))) {
            self.meter
                .update(false, (dst.filled().len() - start) as u64);
        }
        r
    }
}
impl AsyncWrite for Tracked {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let r = Pin::new(&mut self.socket).poll_write(cx, buf);
        if let Poll::Ready(Ok(n)) = r {
            self.meter.update(true, n as u64);
        }
        r
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.socket).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.socket).poll_shutdown(cx)
    }
}

#[cfg(target_os = "linux")]
fn original(stream: &TcpStream) -> Option<SocketAddr> {
    let local = stream.local_addr().ok()?;
    let sock = socket2::SockRef::from(stream);
    let dest = if local.is_ipv4() {
        sock.original_dst_v4()
    } else {
        sock.original_dst_v6()
    }
    .ok()?
    .as_socket()?;
    // Reject direct connects to the service itself, never dial a loop.
    (dest != local && !dest.ip().is_loopback() && !dest.ip().is_unspecified() && dest.port() != 0)
        .then_some(dest)
}
#[cfg(not(target_os = "linux"))]
fn original(_: &TcpStream) -> Option<SocketAddr> {
    None
}

async fn tunnel(target: SocketAddr, meter: &Meter, port: u16) -> io::Result<TcpStream> {
    let mut upstream = TcpStream::connect(("127.0.0.1", port)).await?;
    meter.port.store(upstream.local_addr()?.port(), Relaxed);
    upstream.set_nodelay(true)?;
    upstream.write_all(&[5, 1, 0]).await?;
    let mut answer = [0; 2];
    upstream.read_exact(&mut answer).await?;
    if answer != [5, 0] {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let mut connect = vec![5, 1, 0];
    match target.ip() {
        IpAddr::V4(ip) => {
            connect.push(1);
            connect.extend(ip.octets());
        }
        IpAddr::V6(ip) => {
            connect.push(4);
            connect.extend(ip.octets());
        }
    }
    connect.extend(target.port().to_be_bytes());
    upstream.write_all(&connect).await?;
    let mut header = [0; 4];
    upstream.read_exact(&mut header).await?;
    if header[0] != 5 || header[1] != 0 {
        return Err(io::ErrorKind::ConnectionRefused.into());
    }
    let length = match header[3] {
        1 => 4,
        4 => 16,
        3 => upstream.read_u8().await? as usize,
        _ => return Err(io::ErrorKind::InvalidData.into()),
    };
    let mut bound = [0; 257];
    upstream.read_exact(&mut bound[..length + 2]).await?;
    Ok(upstream)
}
async fn forward(mut client: TcpStream, target: SocketAddr, meter: Arc<Meter>, port: u16) -> u8 {
    // Reclaim abandoned slots after a station disappears without a FIN.
    // A quiet but reachable connection can stay open indefinitely.
    let _ = socket2::SockRef::from(&client).set_tcp_keepalive(
        &socket2::TcpKeepalive::new()
            .with_time(Duration::from_secs(90))
            .with_interval(Duration::from_secs(15))
            .with_retries(4),
    );
    let socket = match timeout(Duration::from_secs(14), tunnel(target, &meter, port)).await {
        Ok(Ok(s)) => s,
        Ok(Err(_)) => return log::REFUSED,
        Err(_) => return log::TIMEOUT,
    };
    meter.stage.store(log::CONNECTED, Relaxed);
    let mut tracked = Tracked {
        socket,
        meter: meter.clone(),
    };
    let _ = client.set_nodelay(true);
    match tokio::io::copy_bidirectional_with_sizes(&mut client, &mut tracked, 8192, 8192).await {
        Ok(_) => log::CLOSED,
        Err(_) => log::BROKEN,
    }
}

fn bind(port: u16, ipv6: bool) -> io::Result<TcpListener> {
    let s = Socket::new(
        if ipv6 { Domain::IPV6 } else { Domain::IPV4 },
        Type::STREAM,
        Some(Protocol::TCP),
    )?;
    s.set_nonblocking(true)?;
    s.set_reuse_address(true)?;
    let addr = if ipv6 {
        s.set_only_v6(true)?;
        IpAddr::from([0u16; 8])
    } else {
        IpAddr::from([0u8; 4])
    };
    s.bind(&SocketAddr::new(addr, port).into())?;
    s.listen(128)?;
    TcpListener::from_std(s.into())
}
async fn accept(
    listener: TcpListener,
    mac: String,
    book: Journal,
    slots: Arc<Semaphore>,
    port: u16,
) {
    loop {
        let Ok((stream, src)) = listener.accept().await else {
            sleep(Duration::from_millis(150)).await;
            continue;
        };
        let target = original(&stream);
        let Ok(mut b) = book.lock() else { return };
        let meter = b.tcp(&mac, src.ip(), target);
        drop(b);
        let Some(target) = target else {
            meter.stage.store(log::NO_TARGET, Relaxed);
            continue;
        };
        let Ok(permit) = slots.clone().try_acquire_owned() else {
            meter.stage.store(log::LIMIT, Relaxed);
            continue;
        };
        tokio::spawn(async move {
            let _permit = permit;
            let stage = forward(stream, target, meter.clone(), port).await;
            meter.stage.store(stage, Relaxed);
        });
    }
}

async fn observe(listener: UnixListener, book: Journal) {
    loop {
        let Ok((mut socket, _)) = listener.accept().await else {
            sleep(Duration::from_millis(250)).await;
            continue;
        };
        let book = book.clone();
        tokio::spawn(async move {
            let Ok(Ok(op)) = timeout(Duration::from_secs(1), socket.read_u8()).await else {
                return;
            };
            if op == b'U' {
                let updated = if let Ok(config) = sys::load() {
                    book.lock().is_ok_and(|mut b| {
                        b.set_policy(&config);
                        true
                    })
                } else {
                    false
                };
                let _ = socket.write_all(if updated { b"1" } else { b"0" }).await;
                return;
            }
            let reply = {
                let Ok(mut b) = book.lock() else { return };
                match op {
                    b'T' => {}
                    b'C' => b.clear(),
                    b'R' => {}
                    _ => return,
                }
                if op == b'T' {
                    b.traffic.snapshot()
                } else {
                    b.snapshot()
                }
            };
            if let Ok(data) = serde_json::to_vec(&reply) {
                let _ = timeout(Duration::from_secs(1), socket.write_all(&data)).await;
            }
        });
    }
}

async fn serve(
    c: Config,
    book: Journal,
    ready: std::sync::mpsc::SyncSender<bool>,
    stop: oneshot::Receiver<()>,
) -> io::Result<()> {
    let mut listeners = Vec::new();
    for (i, mac) in c.macs.iter().enumerate() {
        for v6 in [false, true] {
            if v6 && !std::path::Path::new("/proc/net/if_inet6").exists() {
                continue;
            }
            listeners.push((
                bind(rules::ingress(i), v6)?,
                mac.clone(),
                crate::egress::socks(&c, i),
            ));
        }
    }
    sys::remove(log::EVENTS);
    let events = UnixListener::bind(sys::path(log::EVENTS))?;
    let slots = Arc::new(Semaphore::new(512));
    for (socket, mac, port) in listeners {
        tokio::spawn(accept(socket, mac, book.clone(), slots.clone(), port));
    }
    tokio::spawn(observe(events, book.clone()));
    tokio::spawn(async move {
        let c = Arc::new(c);
        let mut ticks = 0_u32;
        loop {
            sleep(Duration::from_secs(2)).await;
            if c.any_udp() {
                let sample = book.clone();
                let selected = c
                    .macs
                    .iter()
                    .filter(|m| !c.paused(m) && c.udp_for(m) == crate::config::Udp::Proxy)
                    .cloned()
                    .collect::<Vec<_>>();
                let _ =
                    tokio::task::spawn_blocking(move || log::sample_udp(&sample, &selected)).await;
            }
            if let Ok(mut b) = book.lock() {
                b.traffic.tick();
            }
            if ticks.is_multiple_of(3) {
                let sample = book.clone();
                let _ = tokio::task::spawn_blocking(move || crate::traffic::observe(&sample)).await;
            }
            ticks = (ticks + 1) % 30;
            if ticks.is_multiple_of(5) {
                let config = c.clone();
                let _ = tokio::task::spawn_blocking(move || crate::engine::maintain(&config)).await;
            }
            if ticks == 0 {
                let _ = thread::Builder::new().name("pp-tick".into()).spawn(|| {
                    sys::exec("/usr/libexec/rpcd/phoneproxy", &["maintenance"]);
                });
                if let Ok(mut b) = book.lock() {
                    b.prune();
                }
            }
        }
    });
    let _ = ready.send(true);
    let _ = stop.await;
    Ok(())
}

pub struct Relay {
    stop: Option<oneshot::Sender<()>>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Relay {
    pub fn start(c: &Config, book: Journal) -> Result<Self> {
        const ERR: &str = "无法绑定透明代理入口，请检查 TCP 17941 和 18041–18071 端口。";
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let (stop, end) = oneshot::channel();
        let config = c.clone();
        let thread = thread::Builder::new()
            .name("pp-traffic".into())
            .spawn(move || {
                if let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                    .enable_io()
                    .enable_time()
                    .max_blocking_threads(1)
                    .build()
                {
                    let _ = rt.block_on(serve(config, book, tx, end));
                    // Join maintenance before the supervisor removes owned rules.
                    drop(rt);
                }
            })
            .map_err(|_| ERR)?;
        let relay = Self {
            stop: Some(stop),
            thread: Some(thread),
        };
        if rx.recv_timeout(Duration::from_secs(3)) != Ok(true) {
            return Err(ERR);
        }
        Ok(relay)
    }
}
impl Drop for Relay {
    fn drop(&mut self) {
        if let Some(end) = self.stop.take() {
            let _ = end.send(());
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
        sys::remove(log::EVENTS);
    }
}
