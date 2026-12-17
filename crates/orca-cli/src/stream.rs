use anyhow::{anyhow, Result};
use orca_protocol::{RpcNotification, RpcRequest, RpcResponse, SubscribeParams, SubscriptionFilters};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};

/// Connects to the daemon RPC endpoint, subscribes to the given topics/filters,
/// and streams NDJSON `RpcNotification` lines to stdout until EOF or Ctrl+C.
pub async fn stream_notifications(
    endpoint: &str,
    topics: Vec<String>,
    filters: SubscriptionFilters,
) -> Result<()> {
    #[cfg(windows)]
    {
        use tokio::net::windows::named_pipe::ClientOptions;
        let client = ClientOptions::new().open(endpoint)?;
        stream_on_io(client, topics, filters).await
    }
    #[cfg(not(windows))]
    {
        use tokio::net::UnixStream;
        let stream = UnixStream::connect(endpoint).await?;
        stream_on_io(stream, topics, filters).await
    }
}

pub async fn stream_on_io<S>(
    stream: S,
    topics: Vec<String>,
    filters: SubscriptionFilters,
) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let (read_half, mut write_half) = tokio::io::split(stream);
    let params = serde_json::to_value(SubscribeParams { topics, filters })?;
    let req = RpcRequest::new(1, "rpc.subscribe", params);
    let mut line = serde_json::to_string(&req)?;
    line.push('\n');
    write_half.write_all(line.as_bytes()).await?;
    write_half.flush().await?;

    let mut lines = BufReader::new(read_half).lines();
    let Some(ack_line) = lines.next_line().await? else {
        return Err(anyhow!("daemon closed connection before subscribe ack"));
    };
    let ack: RpcResponse = serde_json::from_str(&ack_line)?;
    if let Some(err) = ack.error {
        return Err(anyhow!("subscribe error {}: {}", err.code, err.message));
    }

    while let Some(next_line) = lines.next_line().await? {
        if next_line.trim().is_empty() {
            continue;
        }
        if let Ok(notif) = serde_json::from_str::<RpcNotification>(&next_line) {
            println!("{}", serde_json::to_string(&notif)?);
        } else if let Ok(raw) = serde_json::from_str::<Value>(&next_line) {
            println!("{}", serde_json::to_string(&raw)?);
        }
    }
    Ok(())
}
