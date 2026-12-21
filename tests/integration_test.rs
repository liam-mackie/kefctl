use anyhow::Result;
use bytes::Bytes;
use futures_util::{stream::StreamExt, SinkExt};
use kefctl::kef_control::{KefClient, SourceBytes};
use std::net::SocketAddr;
use std::time::{Duration, Instant};
use tokio::net::TcpListener;
use tokio_util::codec::{BytesCodec, Framed};

async fn mock_kef_server(
    expected_cmd: Vec<u8>,
    response: Vec<u8>,
) -> Result<SocketAddr> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;

    tokio::spawn(async move {
        if let Ok((socket, _)) = listener.accept().await {
            let mut framed = Framed::new(socket, BytesCodec::new());

            if let Some(Ok(cmd)) = framed.next().await {
                assert_eq!(cmd.to_vec(), expected_cmd);
                framed.send(Bytes::from(response)).await.unwrap();
            }
        }
    });

    Ok(addr)
}

async fn mock_kef_server_multi(
    interactions: Vec<(Vec<u8>, Vec<u8>)>,
) -> Result<SocketAddr> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;

    tokio::spawn(async move {
        for (expected_cmd, response) in interactions {
            if let Ok((socket, _)) = listener.accept().await {
                let mut framed = Framed::new(socket, BytesCodec::new());

                if let Some(Ok(cmd)) = framed.next().await {
                    assert_eq!(cmd.to_vec(), expected_cmd);
                    framed.send(Bytes::from(response)).await.unwrap();
                }
            }
        }
    });

    Ok(addr)
}

#[tokio::test]
async fn test_connection_refused_gives_up() -> Result<()> {
    // Bind then drop a listener so the port is known to be closed.
    let port = {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        listener.local_addr()?.port()
    };
    let client = KefClient::new("127.0.0.1".to_string(), port);

    let start = Instant::now();
    let result = tokio::time::timeout(Duration::from_secs(10), client.get_volume())
        .await
        .expect("client kept retrying instead of giving up");
    assert!(result.is_err());
    assert!(start.elapsed() < Duration::from_secs(5));
    Ok(())
}

#[tokio::test]
async fn test_silent_speaker_times_out() -> Result<()> {
    // Accept the connection but never reply.
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    tokio::spawn(async move {
        let _held = listener.accept().await;
        std::future::pending::<()>().await;
    });
    let client = KefClient::new(addr.ip().to_string(), addr.port());

    let result = tokio::time::timeout(Duration::from_secs(10), client.get_volume())
        .await
        .expect("client hung waiting for a reply");
    let err = result.unwrap_err();
    assert!(format!("{err:#}").contains("Timed out waiting for reply"));
    Ok(())
}

#[tokio::test]
async fn test_get_volume() -> Result<()> {
    let expected_cmd = vec![b'G', b'%', 128];
    let response = vec![0, 0, 0, 0, 0, 50, 0];
    let addr = mock_kef_server(expected_cmd, response).await?;
    let client = KefClient::new(addr.ip().to_string(), addr.port());

    let volume = client.get_volume().await?;
    assert_eq!(volume, Some(0.5));

    Ok(())
}

#[tokio::test]
async fn test_set_volume() -> Result<()> {
    let expected_cmd = vec![b'S', b'%', 129, 25];
    let response = vec![0, 17];
    let addr = mock_kef_server(expected_cmd, response).await?;
    let client = KefClient::new(addr.ip().to_string(), addr.port());

    client.set_volume(0.25).await?;

    Ok(())
}

#[tokio::test]
async fn test_get_source() -> Result<()> {
    let expected_cmd = vec![b'G', b'0', 128];
    let response = vec![0, 0, 0, 0, 0, 18, 0];
    let addr = mock_kef_server(expected_cmd, response).await?;
    let client = KefClient::new(addr.ip().to_string(), addr.port());

    let source = client.get_source().await?;
    assert_eq!(source, Some(SourceBytes::Wifi));

    Ok(())
}

#[tokio::test]
async fn test_set_source() -> Result<()> {
    let expected_cmd = vec![b'S', b'0', 129, 31];
    let response = vec![0, 17];
    let addr = mock_kef_server(expected_cmd, response).await?;
    let client = KefClient::new(addr.ip().to_string(), addr.port());

    client.set_source(SourceBytes::Bluetooth).await?;

    Ok(())
}

#[tokio::test]
async fn test_mute() -> Result<()> {
    let interactions = vec![
        (vec![b'G', b'%', 128], vec![0, 0, 0, 0, 0, 50, 0]), // get volume response
        (vec![b'S', b'%', 129, 178], vec![0, 17]), // set volume response
    ];
    let addr = mock_kef_server_multi(interactions).await?;
    let client = KefClient::new(addr.ip().to_string(), addr.port());
    client.mute().await?;
    Ok(())
}

#[tokio::test]
async fn test_unmute() -> Result<()> {
    let interactions = vec![
        (vec![b'G', b'%', 128], vec![0, 0, 0, 0, 0, 178, 0]), // get volume response
        (vec![b'S', b'%', 129, 50], vec![0, 17]),    // set volume response
    ];
    let addr = mock_kef_server_multi(interactions).await?;
    let client = KefClient::new(addr.ip().to_string(), addr.port());
    client.unmute().await?;
    Ok(())
}

#[tokio::test]
async fn test_toggle_mute() -> Result<()> {
    let interactions = vec![
        (vec![b'G', b'%', 128], vec![0, 0, 0, 0, 0, 50, 0]), // get volume response
        (vec![b'S', b'%', 129, 178], vec![0, 17]), // set volume response
    ];
    let addr = mock_kef_server_multi(interactions).await?;
    let client = KefClient::new(addr.ip().to_string(), addr.port());
    client.toggle_mute().await?;
    Ok(())
}

#[tokio::test]
async fn test_turn_off() -> Result<()> {
    let interactions = vec![
        (vec![b'G', b'0', 128], vec![0, 0, 0, 0, 0, 18, 0]), // get source response
        (vec![b'S', b'0', 129, 146], vec![0, 17]), // set source response
    ];
    let addr = mock_kef_server_multi(interactions).await?;
    let client = KefClient::new(addr.ip().to_string(), addr.port());
    client.turn_off().await?;
    Ok(())
}

#[tokio::test]
async fn test_turn_on() -> Result<()> {
    let interactions = vec![
        (vec![b'G', b'0', 128], vec![0, 0, 0, 0, 0, 146, 0]), // get source response
        (vec![b'S', b'0', 129, 18], vec![0, 17]),    // set source response
    ];
    let addr = mock_kef_server_multi(interactions).await?;
    let client = KefClient::new(addr.ip().to_string(), addr.port());
    client.turn_on().await?;
    Ok(())
}

#[tokio::test]
async fn test_toggle_power() -> Result<()> {
    let interactions = vec![
        (vec![b'G', b'0', 128], vec![0, 0, 0, 0, 0, 18, 0]), // get source response
        (vec![b'S', b'0', 129, 146], vec![0, 17]), // set source response
    ];
    let addr = mock_kef_server_multi(interactions).await?;
    let client = KefClient::new(addr.ip().to_string(), addr.port());
    client.toggle_power().await?;
    Ok(())
}

#[tokio::test]
async fn test_increment_volume() -> Result<()> {
    let interactions = vec![
        (vec![b'G', b'%', 128], vec![0, 0, 0, 0, 0, 50, 0]), // get volume response
        (vec![b'S', b'%', 129, 55], vec![0, 17]), // set volume response
    ];
    let addr = mock_kef_server_multi(interactions).await?;
    let client = KefClient::new(addr.ip().to_string(), addr.port());
    let new_volume = client.increment_volume().await?;
    assert_eq!(new_volume, Some(0.55));
    Ok(())
}

#[tokio::test]
async fn test_decrement_volume() -> Result<()> {
    let interactions = vec![
        (vec![b'G', b'%', 128], vec![0, 0, 0, 0, 0, 50, 0]), // get volume response
        (vec![b'S', b'%', 129, 45], vec![0, 17]), // set volume response
    ];
    let addr = mock_kef_server_multi(interactions).await?;
    let client = KefClient::new(addr.ip().to_string(), addr.port());
    let new_volume = client.decrement_volume().await?;
    assert_eq!(new_volume, Some(0.45));
    Ok(())
}
