use super::*;
use tokio::net::TcpListener;
use tokio_tungstenite::{
    accept_hdr_async,
    tungstenite::handshake::server::{Request, Response},
};

#[tokio::test]
async fn wait_for_auth_ok_before_sending_character_or_map_and_stop_on_rejection() {
    let value = cg_maze_auth::issue(&[1u8; 32].into(), &[2u8; 32].into());
    let credential = Credential::parse(&value).unwrap();
    for reply in [None, Some("error"), Some("auth_ok")] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}/v1/maze/sync", listener.local_addr().unwrap());
        let peer = async {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut ws = accept_hdr_async(tcp, |_: &Request, mut response: Response| {
                if reply.is_some() {
                    response
                        .headers_mut()
                        .insert("x-heimowan-challenge", "ab".repeat(32).parse().unwrap());
                }
                response
                    .headers_mut()
                    .insert(CREDIT_HEADER, "1".parse().unwrap());
                Ok(response)
            })
            .await
            .unwrap();
            let Some(kind) = reply else {
                assert!(!matches!(ws.next().await, Some(Ok(Message::Text(_)))));
                return;
            };
            let first = ws.next().await.unwrap().unwrap();
            assert_eq!(
                first.to_text().unwrap(),
                credential.response(&"ab".repeat(32)).unwrap()
            );
            assert!(timeout(Duration::from_millis(30), ws.next()).await.is_err());
            ws.send(Message::text(json!({"type":kind}).to_string()))
                .await
                .unwrap();
            let frame = ws.next().await;
            if kind == "auth_ok" {
                let message = frame.unwrap().unwrap();
                let hello: serde_json::Value =
                    serde_json::from_str(message.to_text().unwrap()).unwrap();
                assert_eq!(hello["character"], "甲");
                assert_eq!(hello["sample"]["map"], "1/2/3");
            } else {
                assert!(!matches!(frame, Some(Ok(Message::Text(_)))));
            }
        };
        let channel = Channel::parse("露比 I");
        let (_input, mut samples) = watch::channel(Reading {
            sample: Arc::new(crate::online::tests::sample()),
            recheck: 0,
        });
        let (reports, _output) = watch::channel(Report::default());
        let client = connect(
            &url,
            Some(&credential),
            &channel,
            "甲",
            &mut samples,
            &reports,
        );
        let (failure, _) = timeout(Duration::from_secs(4), async { tokio::join!(client, peer) })
            .await
            .unwrap();
        assert_eq!(
            matches!(failure, Failure::Reject(_)),
            reply != Some("auth_ok")
        );
    }
}
