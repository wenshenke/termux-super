use serde_json::json;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::unix::OwnedWriteHalf;
use tokio::net::UnixStream;
use tokio::time::{timeout, Duration};

mod common;
use common::{collect_until_end, setup, text_turn};

async fn read_line(stream: &mut UnixStream) -> serde_json::Value {
    let mut reader = tokio::io::BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).await.unwrap();
    serde_json::from_str::<serde_json::Value>(line.trim()).unwrap()
}

async fn call(stream: &mut UnixStream, id: u64, method: &str, params: Option<serde_json::Value>) {
    let body = json!({"id": id, "method": method, "params": params});
    stream
        .write_all(serde_json::to_string(&body).unwrap().as_bytes())
        .await
        .unwrap();
    stream.write_all(b"\n").await.unwrap();
    stream.flush().await.unwrap();
}

async fn call_write(
    write: &mut OwnedWriteHalf,
    id: u64,
    method: &str,
    params: Option<serde_json::Value>,
) {
    let body = json!({"id": id, "method": method, "params": params});
    write
        .write_all(serde_json::to_string(&body).unwrap().as_bytes())
        .await
        .unwrap();
    write.write_all(b"\n").await.unwrap();
    write.flush().await.unwrap();
}

async fn read_msg(reader: &mut BufReader<tokio::net::unix::OwnedReadHalf>) -> serde_json::Value {
    let mut line = String::new();
    timeout(Duration::from_secs(5), reader.read_line(&mut line))
        .await
        .expect("read timed out")
        .expect("read eof");
    serde_json::from_str::<serde_json::Value>(line.trim()).unwrap()
}

#[tokio::test]
async fn rpc_get_snapshot_send_command_and_unknown_method() {
    let env = setup(vec![text_turn("x")]).await;
    let socket = env
        ._temp
        .as_ref()
        .expect("temp dir")
        .path()
        .join("agent.sock");
    let server = agent_runtime::rpc::serve(socket.clone(), env.handle.clone())
        .await
        .expect("rpc serve");

    let mut stream = UnixStream::connect(&socket).await.expect("connect");

    call(&mut stream, 1, "get_snapshot", None).await;
    let resp = read_line(&mut stream).await;
    assert!(resp.get("result").is_some(), "get_snapshot: {resp}");
    assert_eq!(resp["result"]["provider"], "mock");

    call(
        &mut stream,
        2,
        "send_command",
        Some(json!({"command": {"type": "listRegisteredTools"}})),
    )
    .await;
    let resp = read_line(&mut stream).await;
    assert!(resp["result"]["ok"].as_bool().unwrap(), "{resp}");

    call(&mut stream, 3, "no_such_method", None).await;
    let resp = read_line(&mut stream).await;
    assert_eq!(resp["error"]["code"], -32601);

    server.shutdown();
    env.runtime.shutdown().await;
}

#[tokio::test]
async fn rpc_subscribe_replays_missed_events_then_streams_live() {
    let env = setup(vec![text_turn("第一轮"), text_turn("第二轮")]).await;
    let socket = env
        ._temp
        .as_ref()
        .expect("temp dir")
        .path()
        .join("agent.sock");
    let server = agent_runtime::rpc::serve(socket.clone(), env.handle.clone())
        .await
        .expect("rpc serve");

    // First run produces a batch of events before the RPC client subscribes.
    let reply = env
        .handle
        .send_command(agent_protocol::AgentCommand::Prompt {
            text: "第一轮".to_string(),
            images: Vec::new(),
            cwd: None,
        })
        .await;
    assert!(reply.ok, "{:?}", reply.error);
    let mut events = env.handle.subscribe_events();
    collect_until_end(&mut events).await;
    let snap0 = env.handle.snapshot().await;
    let last_seq_0 = snap0.last_event_seq;
    assert!(last_seq_0 > 0, "first run must emit events");

    let stream = UnixStream::connect(&socket).await.expect("connect");
    let (read, mut write) = stream.into_split();
    let mut reader = BufReader::new(read);

    // Subscribe from seq 0: the server replays every missed event with seq > 0.
    call_write(&mut write, 1, "subscribe", Some(json!({"sinceSeq": 0}))).await;
    let resp = read_msg(&mut reader).await;
    let last_seq = resp["result"]["lastSeq"].as_u64().expect("lastSeq");
    assert_eq!(last_seq, last_seq_0);
    assert_eq!(resp["result"]["sinceSeq"].as_u64(), Some(0));

    let mut replayed: Vec<u64> = Vec::new();
    while replayed.len() < last_seq as usize {
        let msg = read_msg(&mut reader).await;
        let Some(ev) = msg.get("params") else {
            continue;
        };
        replayed.push(ev["seq"].as_u64().expect("seq"));
    }
    replayed.sort();
    replayed.dedup();
    assert_eq!(
        replayed.len(),
        last_seq as usize,
        "replayed events duplicated"
    );
    for (i, seq) in replayed.iter().enumerate() {
        assert_eq!(*seq, i as u64 + 1, "replayed seq gap");
    }

    // Second prompt: events emitted after the subscribe arrive live.
    let reply = env
        .handle
        .send_command(agent_protocol::AgentCommand::Prompt {
            text: "第二轮".to_string(),
            images: Vec::new(),
            cwd: None,
        })
        .await;
    assert!(reply.ok, "{:?}", reply.error);
    collect_until_end(&mut events).await;
    let snap1 = env.handle.snapshot().await;
    let target = snap1.last_event_seq;
    let expected_live = (target - last_seq) as usize;

    let mut live: Vec<u64> = Vec::new();
    while live.len() < expected_live {
        let msg = read_msg(&mut reader).await;
        let Some(ev) = msg.get("params") else {
            continue;
        };
        let seq = ev["seq"].as_u64().expect("seq");
        assert!(seq > last_seq, "stale/live duplicate seq {seq}");
        live.push(seq);
    }
    live.sort();
    live.dedup();
    assert_eq!(live.len(), expected_live, "live events duplicated");
    for (i, seq) in live.iter().enumerate() {
        assert_eq!(*seq, last_seq + i as u64 + 1, "live seq gap");
    }
    assert_eq!(
        snap1.last_event_seq,
        *live.last().expect("live seq"),
        "snapshot last_event_seq must continue from live events"
    );

    server.shutdown();
    env.runtime.shutdown().await;
}
