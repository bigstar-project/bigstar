//! Rebuild only the WAN endpoint. The UDP socket and learned emulator address
//! live for the whole match, including reconnects.
use super::*;
use serde_json::{json, Value};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

use super::diagnostics::NetworkTrace;
use futures_util::stream::{SplitSink, SplitStream};
use tokio::sync::mpsc;

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;
type Error = Box<dyn std::error::Error + Send + Sync>;

// Observe server decisions even while negotiate() is waiting on ICE instead of signaling.
// Only protocol messages enter this bounded queue, in their original order.
struct SignalSocket {
    writer: SplitSink<Socket, WebSocketMessage>,
    incoming: mpsc::Receiver<Result<Value, Error>>,
    reader: tokio::task::JoinHandle<()>,
    trace: NetworkTrace,
}

impl SignalSocket {
    fn new(socket: Socket, trace: NetworkTrace) -> Self {
        let (writer, mut stream) = socket.split();
        let (sender, incoming) = mpsc::channel(32);
        let reader_trace = trace.clone();
        let reader = tokio::spawn(async move {
            loop {
                let value = read_message(&mut stream, &reader_trace).await;
                if let Ok(value) = &value {
                    if value["type"] == "signal-diagnostic" {
                        // Only locally recognized metadata is copied into the shareable report.
                        reader_trace.event("server-decision", server_fields(value));
                        continue;
                    }
                }
                if let Err(error) = &value {
                    reader_trace.event(
                        "signaling-read-error",
                        json!({"errorKind":error_kind(error.as_ref())}),
                    );
                }
                let failed = value.is_err();
                if sender.send(value).await.is_err() || failed {
                    break;
                }
            }
        });
        Self {
            writer,
            incoming,
            reader,
            trace,
        }
    }
}

impl Drop for SignalSocket {
    fn drop(&mut self) {
        self.reader.abort();
    }
}

fn server_fields(value: &Value) -> Value {
    let label = |key: &str| {
        value[key].as_str().filter(|s| {
            !s.is_empty() && s.len() <= 32 && s.bytes().all(|b| b.is_ascii_lowercase() || b == b'-')
        })
    };
    let room = value["roomTrace"]
        .as_str()
        .filter(|s| s.len() == 16 && s.bytes().all(|b| b.is_ascii_hexdigit()));
    json!({"from": label("from"), "kind": label("kind"), "outcome": label("outcome"),
        "roomTrace": room, "serverUnixMs": value["serverUnixMs"].as_u64(),
        "receivedId": value["receivedId"].as_u64(), "currentId": value["currentId"].as_u64()})
}

async fn message(ws: &mut SignalSocket) -> Result<Value, Error> {
    ws.incoming
        .recv()
        .await
        .ok_or_else(|| io::Error::other("signaling reader closed"))?
}

#[derive(Debug)]
struct NewConnection(u64);

impl std::fmt::Display for NewConnection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "signaling connection superseded by {}", self.0)
    }
}
impl std::error::Error for NewConnection {}

async fn read_message(ws: &mut SplitStream<Socket>, trace: &NetworkTrace) -> Result<Value, Error> {
    loop {
        let item = ws
            .next()
            .await
            .ok_or_else(|| io::Error::other("signaling closed"))??;
        match item {
            WebSocketMessage::Text(text) => {
                let value: Value = serde_json::from_str(&text)?;
                if value["type"] == "peer-left" {
                    trace.event("signaling-peer-left", json!({
                        "peerRole": value["role"].as_str().filter(|v| matches!(*v, "offer" | "answer")),
                        "closeCode": value["closeCode"].as_u64(), "wasClean": value["wasClean"].as_bool()
                    }));
                }
                if value["type"] == "error" {
                    let reason = value["error"].as_str().filter(|v| {
                        matches!(
                            *v,
                            "unsupported message"
                                | "invalid json"
                                | "binary messages are not supported"
                        )
                    });
                    trace.event("signaling-rejection", json!({"reason":reason}));
                    return Err(
                        io::Error::other(format!("signaling error: {}", value["error"])).into(),
                    );
                }
                return Ok(value);
            }
            WebSocketMessage::Close(frame) => {
                trace.event(
                    "websocket-close",
                    json!({"code":frame.map(|f|u16::from(f.code))}),
                );
                return Err(io::Error::other("signaling closed").into());
            }
            _ => {}
        }
    }
}

fn connection_id(value: &Value) -> Option<u64> {
    (value["type"] == "ready-for-offer")
        .then(|| value["connectionId"].as_u64())
        .flatten()
}

async fn wait_ready(ws: &mut SignalSocket, after: u64) -> Result<u64, Error> {
    loop {
        let value = message(ws).await?;
        if let Some(id) = connection_id(&value) {
            ws.trace.event(
                "ready",
                json!({"receivedId":id,"after":after,"accepted":id>after}),
            );
        } else if value["type"] == "sdp" {
            ws.trace.event(
                "sdp-before-ready",
                json!({"receivedId":value["connectionId"].as_u64(),"after":after}),
            );
        }
        if let Some(id) = connection_id(&value).filter(|id| *id > after) {
            return Ok(id);
        }
    }
}

async fn wait_sdp(ws: &mut SignalSocket, id: u64, kind: &str) -> Result<String, Error> {
    ws.trace
        .event("waiting-sdp", json!({"expectedId":id, "expectedKind":kind}));
    loop {
        let value = message(ws).await?;
        if let Some(new_id) = connection_id(&value).filter(|new_id| *new_id > id) {
            return Err(Box::new(NewConnection(new_id)));
        }
        if value["type"] == "sdp" {
            ws.trace.event("sdp-received", json!({"expectedId":id,"expectedKind":kind,
                "receivedId":value["connectionId"].as_u64(),"kind":value["sdpType"].as_str().filter(|v| matches!(*v,"offer"|"answer")),
                "accepted": value["sdpType"] == kind && value["connectionId"] == id}));
        }
        if value["type"] == "sdp" && value["sdpType"] == kind && value["connectionId"] == id {
            return value["sdp"]
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| io::Error::other("missing SDP").into());
        }
    }
}

async fn send_sdp(
    ws: &mut SignalSocket,
    endpoint: &WebRtcEndpoint,
    id: u64,
    kind: &str,
) -> Result<(), Error> {
    let description = endpoint
        .peer_connection
        .local_description()
        .ok_or_else(|| io::Error::other("missing local SDP"))?;
    ws.trace
        .event("sdp-send-start", json!({"id":id,"kind":kind}));
    ws.writer.send(WebSocketMessage::Text(
        json!({
            "type": "sdp", "sdpType": kind, "sdp": description.sdp.to_string(), "connectionId": id,
        })
        .to_string()
        .into(),
    ))
    .await?;
    ws.trace.event("sdp-sent", json!({"id":id,"kind":kind}));
    Ok(())
}

async fn negotiate(
    ws: &mut SignalSocket,
    id: u64,
    role: &str,
    ice: &[String],
    reporter: &mut DiagnosticsReporter,
) -> Result<WebRtcEndpoint, Error> {
    let offer = if role == "answer" {
        Some(wait_sdp(ws, id, "offer").await?)
    } else {
        None
    };
    let mut endpoint = create_endpoint(ice.to_vec(), reporter)
        .await
        .map_err(|error| io::Error::other(error.to_string()))?;
    let remote = if let Some(offer) = offer {
        endpoint
            .peer_connection
            .set_local_description(datachannel_wrapper::SdpType::Rollback)?;
        offer
    } else {
        send_sdp(ws, &endpoint, id, "offer").await?;
        wait_sdp(ws, id, "answer").await?
    };
    let remote_kind = if role == "answer" { "offer" } else { "answer" };
    reporter.observe_remote_sdp(remote_kind, &remote);
    endpoint
        .peer_connection
        .set_remote_description(datachannel_wrapper::SessionDescription {
            sdp_type: sdp_type_from_str(remote_kind)?,
            sdp: datachannel_wrapper::sdp::parse_sdp(&remote, false)?,
        })?;
    if role == "answer" {
        send_sdp(ws, &endpoint, id, "answer").await?;
    }
    wait_connected(&mut endpoint, reporter)
        .await
        .map_err(|error| io::Error::other(error.to_string()))?;
    Ok(endpoint)
}

async fn monitor_signal(ws: &mut SignalSocket, id: u64) -> Result<u64, Error> {
    let mut ping = tokio::time::interval(Duration::from_secs(5));
    let mut last_received = Instant::now();
    let mut pong_count = 0_u64;
    loop {
        tokio::select! {
            value = message(ws) => {
                let value = value?;
                last_received = Instant::now();
                match value["type"].as_str() {
                    Some("pong") => pong_count += 1,
                    Some("sdp") => ws.trace.event("sdp-while-connected", json!({"receivedId":value["connectionId"].as_u64(),"activeId":id})),
                    Some("ready-for-offer") => ws.trace.event("ready-while-connected", json!({"receivedId":connection_id(&value),"activeId":id})),
                    _ => {}
                }
                if let Some(next) = connection_id(&value).filter(|next| *next > id) { return Ok(next); }
            }
            _ = ping.tick() => {
                ws.trace.event("signaling-liveness", json!({"lastReceiveAgeMs":last_received.elapsed().as_millis(),"pongs":pong_count}));
                if last_received.elapsed() >= Duration::from_secs(15) {
                    ws.trace.event("signaling-heartbeat-timeout", json!({"pongs":pong_count}));
                    return Err(io::Error::new(io::ErrorKind::TimedOut, "signaling heartbeat timed out").into());
                }
                ws.writer.send(WebSocketMessage::Text(json!({"type":"ping"}).to_string().into())).await?;
            }
        }
    }
}

fn error_kind(error: &(dyn std::error::Error + 'static)) -> String {
    if let Some(error) = error.downcast_ref::<io::Error>() {
        return format!("{:?}", error.kind());
    }
    use tokio_tungstenite::tungstenite::Error as WsError;
    if let Some(error) = error.downcast_ref::<WsError>() {
        return match error {
            WsError::Io(io) => format!("websocket-io-{:?}", io.kind()),
            WsError::Http(response) => format!("websocket-http-{}", response.status().as_u16()),
            WsError::ConnectionClosed | WsError::AlreadyClosed => "websocket-closed".to_owned(),
            WsError::Tls(_) => "websocket-tls".to_owned(),
            WsError::Protocol(_) => "websocket-protocol".to_owned(),
            WsError::Capacity(_) | WsError::WriteBufferFull(_) => "websocket-capacity".to_owned(),
            _ => "websocket".to_owned(),
        };
    }
    "protocol".to_owned()
}

async fn request_restart(ws: &mut SignalSocket, id: u64) -> Result<(), Error> {
    let result = ws
        .writer
        .send(WebSocketMessage::Text(
            json!({"type":"restart", "connectionId":id})
                .to_string()
                .into(),
        ))
        .await;
    ws.trace
        .event("restart-send", json!({"id":id,"success":result.is_ok()}));
    result?;
    Ok(())
}

pub(super) async fn run(config: SignalingWebRtcConfig) -> Result<(), Error> {
    let role = role_from_side(&config.side);
    let mut reporter = DiagnosticsReporter::new(config.status_file, role);
    reporter.set_signaling(
        config.signal_url.split('?').next().unwrap_or_default(),
        &config.session,
    );
    let socket = TokioUdpSocket::bind(config.local_bind).await?;
    let target = Arc::new(TokioMutex::new(config.local_target));
    let url = format!(
        "{}&recovery=1&diagnostics=1",
        build_signal_url(&config.signal_url, &config.session, role)
    );
    // Authentication query parameters are deliberately absent from this log.
    println!(
        "bigstar-net-bridge recovery: started role={role} local={}",
        socket.local_addr()?
    );
    let mut ws: Option<SignalSocket> = None;
    let mut ice = config.stun_servers;
    if !ice.is_empty() {
        reporter.set_ice_servers(ice.clone(), "command-line");
    }
    let mut pending_id = None;
    let mut last_id = 0;
    let mut deadline = Instant::now() + Duration::from_secs(45);
    loop {
        let attempt = async {
            while test_outage_active() {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            if ws.is_none() {
                reporter.trace.event("signaling-connect-start", json!({}));
                let (mut signal, _) = connect_async(&url).await?;
                reporter.trace.event("waiting-hello", json!({}));
                let hello = wait_signal_hello(&mut signal)
                    .await
                    .map_err(|error| io::Error::other(error.to_string()))?;
                if hello["recoveryVersion"] != 1 {
                    return Err(io::Error::new(
                        io::ErrorKind::Unsupported,
                        "server does not support reconnect; update signaling server",
                    )
                    .into());
                }
                if ice.is_empty() {
                    ice = parse_server_ice_servers(&hello);
                    if ice.is_empty() && config.fallback_to_default_stun {
                        ice.push(DEFAULT_STUN_SERVER.to_owned());
                    }
                    reporter.set_ice_servers(ice.clone(), "signaling-server");
                }
                reporter.trace.connection_id = None;
                reporter.trace.room_trace = hello["roomTrace"]
                    .as_str()
                    .filter(|s| s.len() == 16 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                    .map(str::to_owned);
                reporter.trace.event(
                    "signaling-open",
                    json!({"serverDiagnosticsVersion":hello["diagnosticsVersion"].as_u64()}),
                );
                ws = Some(SignalSocket::new(signal, reporter.trace.clone()));
                last_id = 0;
            }
            let signal = ws.as_mut().expect("signaling connected");
            let id = match pending_id.take() {
                Some(id) => id,
                None => wait_ready(signal, last_id).await?,
            };
            last_id = id;
            reporter.trace.connection_id = Some(id);
            signal.trace.connection_id = Some(id);
            reporter
                .trace
                .event("negotiation-start", json!({"timeoutMs":12000}));
            // One broken ICE attempt must leave time for another attempt.
            match tokio::time::timeout(
                Duration::from_secs(12),
                negotiate(signal, id, role, &ice, &mut reporter),
            )
            .await
            {
                Ok(result) => result,
                Err(_) => Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "WebRTC negotiation timed out",
                )
                .into()),
            }
        };
        let mut discarded_udp = 0_u64;
        let established = {
            let connection =
                tokio::time::timeout_at(tokio::time::Instant::from_std(deadline), attempt);
            tokio::pin!(connection);
            let mut discarded = [0u8; 65536];
            loop {
                tokio::select! {
                    result = &mut connection => break result,
                    received = socket.recv_from(&mut discarded) => {
                        // UDP packets belong to the unavailable transport. Replaying
                        // old ENet connect requests can occupy the server's only
                        // peer slot with a connection the client already abandoned.
                        // ENet and the input protocol retransmit what is still needed.
                        if received.is_ok() { discarded_udp += 1; }
                        if let Err(error) = received {
                            if error.kind() != io::ErrorKind::ConnectionReset {
                                return Err(error.into());
                            }
                        }
                    }
                }
            }
        };
        reporter.trace.event("negotiation-end", json!({"discardedLocalDatagrams":discarded_udp,"connected":matches!(&established, Ok(Ok(_)))}));
        let endpoint = match established {
            Ok(Ok(endpoint)) => endpoint,
            Err(_) => {
                let error = io::Error::new(io::ErrorKind::TimedOut, "reconnect deadline exceeded");
                reporter
                    .trace
                    .event("reconnect-deadline", json!({"lastId":last_id}));
                reporter.fail(&error);
                return Err(error.into());
            }
            Ok(Err(error)) => {
                if let Some(next) = error.downcast_ref::<NewConnection>() {
                    reporter.trace.event("superseded", json!({"nextId":next.0}));
                    pending_id = Some(next.0);
                    continue;
                }
                if error
                    .downcast_ref::<io::Error>()
                    .is_some_and(|e| e.kind() == io::ErrorKind::Unsupported)
                {
                    reporter.fail(error.as_ref());
                    return Err(error);
                }
                reporter.trace.event(
                    "negotiation-retry",
                    json!({"errorKind":error_kind(error.as_ref())}),
                );
                println!("bigstar-net-bridge recovery: negotiation retry");
                if error
                    .downcast_ref::<io::Error>()
                    .is_some_and(|e| e.kind() == io::ErrorKind::TimedOut)
                {
                    if let Some(signal) = ws.as_mut() {
                        if request_restart(signal, last_id).await.is_err() {
                            ws = None;
                        }
                    }
                } else {
                    ws = None;
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
                continue;
            }
        };
        reporter.finish_recovery();
        println!("bigstar-net-bridge recovery: connected connectionId={last_id}");
        let signal = ws.as_mut().expect("connected endpoint has signaling");
        let restart = tokio::select! {
            result = run_webrtc_udp_tunnel_on_socket(endpoint, &socket, &target, config.local_target.is_some(), &mut reporter) => {
                reporter.trace.event("tunnel-ended", json!({"errorKind":result.as_ref().err().map(|e|error_kind(e.as_ref()))}));
                if let Err(error) = result { println!("bigstar-net-bridge recovery: tunnel ended: {error}"); }
                true
            }
            result = monitor_signal(signal, last_id) => {
                match result {
                    Ok(id) => {
                        reporter.trace.event("peer-restart", json!({"nextId":id}));
                        pending_id = Some(id);
                    }
                    Err(error) => {
                        reporter.trace.event("signaling-lost", json!({"errorKind":error_kind(error.as_ref())}));
                        ws = None;
                    }
                }
                false
            }
        };
        if restart {
            if let Some(signal) = ws.as_mut() {
                if request_restart(signal, last_id).await.is_err() {
                    ws = None;
                }
            }
        }
        deadline = Instant::now() + Duration::from_secs(60);
        reporter.begin_recovery();
    }
}
