use serde_json::json;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
use tokio::net::UnixStream;

mod common;
use common::{setup, text_turn};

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

#[tokio::test]
async fn rpc_get_snapshot_send_command_and_unknown_method() {
    let env = setup(vec![text_turn("x")]).await;
    let socket = env._temp.path().join("agent.sock");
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
