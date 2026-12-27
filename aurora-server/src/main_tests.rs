// 服务端端到端集成测试（通过 include! 挂入 main.rs）。
mod tests {
    use super::*;
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::{connect_async, tungstenite::Message};

    #[test]
    fn default_bind_listens_on_all_interfaces() {
        assert_eq!(default_bind(), "0.0.0.0:8765");
        assert_eq!(bind_is_loopback(&default_bind()), Some(false));
        assert_eq!(bind_is_loopback("127.0.0.1:18765"), Some(true));
        assert_eq!(bind_is_loopback("[::1]:8765"), Some(true));
        assert_eq!(bind_is_loopback("0.0.0.0:8765"), Some(false));
        assert_eq!(bind_is_loopback("192.168.1.10:8765"), Some(false));
        assert_eq!(bind_is_loopback("localhost:8765"), None);
    }

    #[tokio::test]
    async fn create_join_and_room_limits() {
        let state = AppState::new(2);
        let (host_tx, mut host_rx) = mpsc::channel(8);
        let (ctrl_tx, _ctrl_rx) = mpsc::channel(8);
        let ip = "127.0.0.1".parse().unwrap();
        let (host, _) = create_room(&state, "123456789", &host_tx, ip).unwrap();
        assert_eq!(host, "123456789");
        assert!(matches!(
            create_room(&state, "123456789", &host_tx, ip),
            Err(RelayError::Conflict)
        ));
        let (code, peer) = join_room(&state, "123456789", &ctrl_tx, ip).unwrap();
        assert_eq!(code, "123456789");
        assert_eq!(peer.id, 2);
        notify_host_joined(&state, &code, peer.id).await;
        assert!(matches!(
            host_rx.recv().await.unwrap(),
            PeerOutbound::Json(RelayServerMessage::PeerJoined)
        ));
        assert!(matches!(
            join_room(&state, "123456789", &ctrl_tx, ip),
            Err(RelayError::RoomFull)
        ));
    }

    #[test]
    fn repeated_join_attempts_are_rate_limited_per_room() {
        let state = AppState::new(2);
        let (host_tx, _host_rx) = mpsc::channel(16);
        let (ctrl_tx, _ctrl_rx) = mpsc::channel(8);
        let ip = "127.0.0.1".parse().unwrap();
        create_room(&state, "123456789", &host_tx, ip).unwrap();
        for _ in 0..JOIN_ATTEMPTS_LIMIT {
            let (_, peer) = join_room(&state, "123456789", &ctrl_tx, ip).unwrap();
            leave_room(&state, "123456789", Role::Controller, peer.id);
        }
        assert!(matches!(
            join_room(&state, "123456789", &ctrl_tx, ip),
            Err(RelayError::RateLimited)
        ));
    }

    #[test]
    fn join_attempts_are_rate_limited_per_source_ip_across_rooms() {
        let state = AppState::new(4);
        let (tx, _rx) = mpsc::channel(8);
        let attacker: IpAddr = "203.0.113.9".parse().unwrap();
        for _ in 0..IP_JOIN_LIMIT {
            assert!(matches!(
                join_room(&state, "123456789", &tx, attacker),
                Err(RelayError::RoomMissing)
            ));
        }
        assert!(matches!(
            join_room(&state, "123456789", &tx, attacker),
            Err(RelayError::RateLimited)
        ));
        let other: IpAddr = "198.51.100.7".parse().unwrap();
        assert!(matches!(
            join_room(&state, "123456789", &tx, other),
            Err(RelayError::RoomMissing)
        ));
    }

    #[test]
    fn active_room_quota_is_enforced_per_source_ip() {
        let state = AppState::new(64);
        let (tx, _rx) = mpsc::channel(8);
        let ip: IpAddr = "203.0.113.10".parse().unwrap();
        let mut peers = Vec::new();
        for index in 0..IP_ACTIVE_ROOMS_LIMIT {
            let digit = (b'2' + index as u8) as char;
            let code = format!("1234567{digit}{digit}");
            let (_, peer) = create_room(&state, &code, &tx, ip).unwrap();
            peers.push((code, peer));
        }
        assert!(matches!(
            create_room(&state, "123456792", &tx, ip),
            Err(RelayError::RateLimited)
        ));
        let (code, peer) = peers.pop().unwrap();
        leave_room(&state, &code, Role::Host, peer.id);
        assert!(create_room(&state, "123456792", &tx, ip).is_ok());
    }

    #[test]
    fn create_attempt_window_is_enforced_per_source_ip() {
        let state = AppState::new(64);
        let (tx, _rx) = mpsc::channel(8);
        let ip: IpAddr = "203.0.113.11".parse().unwrap();
        for index in 0..IP_CREATE_LIMIT {
            let d1 = (index / 10) % 10; let d2 = index % 10;
            let code = format!("12{d1}{d2}56722");
            let (_, peer) = create_room(&state, &code, &tx, ip).unwrap();
            leave_room(&state, &code, Role::Host, peer.id);
        }
        assert!(matches!(
            create_room(&state, "123456792", &tx, ip),
            Err(RelayError::RateLimited)
        ));
    }

    #[test]
    fn forwarded_for_is_ignored_unless_proxy_is_trusted() {
        use axum::http::{HeaderName, HeaderValue};
        let peer: IpAddr = "127.0.0.1".parse().unwrap();
        let headers: HeaderMap = [(
            HeaderName::from_static("x-forwarded-for"),
            HeaderValue::from_static("203.0.113.5, 10.0.0.2"),
        )]
        .into_iter()
        .collect();
        assert_eq!(resolve_client_ip(peer, &headers, false), peer);
        assert_eq!(
            resolve_client_ip(peer, &headers, true),
            "10.0.0.2".parse::<IpAddr>().unwrap()
        );
        let real_ip: HeaderMap = [(
            HeaderName::from_static("x-real-ip"),
            HeaderValue::from_static("198.51.100.8"),
        )]
        .into_iter()
        .collect();
        assert_eq!(
            resolve_client_ip(peer, &real_ip, true),
            "198.51.100.8".parse::<IpAddr>().unwrap()
        );
    }

    #[test]
    fn invalid_codes_are_rejected() {
        let state = AppState::new(1);
        let (tx, _rx) = mpsc::channel(1);
        assert!(matches!(
            create_room(&state, "ABC", &tx, "127.0.0.1".parse().unwrap()),
            Err(RelayError::InvalidCode)
        ));
    }

    async fn send_client(
        socket: &mut tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
        >,
        message: RelayClientMessage,
    ) {
        socket
            .send(Message::text(serde_json::to_string(&message).unwrap()))
            .await
            .unwrap();
    }

    async fn recv_client(
        socket: &mut tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
        >,
    ) -> RelayServerMessage {
        loop {
            let message = tokio::time::timeout(Duration::from_secs(3), socket.next())
                .await
                .expect("relay response timeout")
                .expect("socket closed")
                .expect("websocket error");
            if let Message::Text(text) = message {
                return serde_json::from_str(text.as_str()).unwrap();
            }
        }
    }

    async fn expect_no_message(
        socket: &mut tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
        >,
        window: Duration,
    ) {
        if let Ok(Some(Ok(message))) = tokio::time::timeout(window, socket.next()).await {
            panic!("unexpected relay message: {message:?}");
        }
    }

    #[tokio::test]
    async fn shared_room_routes_each_controller_to_its_own_host_slot() {
        let state = AppState::new(4);
        let ip = "127.0.0.1".parse().unwrap();
        let token = [7; 32];
        let code = "123456789";
        let (tx, _room_rx) = mpsc::channel(8);
        let (_, supervisor) = create_room_inner(&state, code, &tx, ip, Some(token)).unwrap();
        assert!(matches!(
            attach_host(&state, code, &tx, ip, &[9; 32], 0),
            Err(RelayError::Unauthorized)
        ));
        let mut peers = Vec::new();
        let mut sockets = Vec::new();
        for index in 0..aurora_common::proto::MAX_ROOM_CLIENTS {
            let (host_tx, mut host_rx) = mpsc::channel(4);
            let (_, host) = attach_host(&state, code, &host_tx, ip, &token, index).unwrap();
            assert!(matches!(
                host_rx.recv().await,
                Some(PeerOutbound::Json(RelayServerMessage::Created { .. }))
            ));
            let (client_tx, client_rx) = mpsc::channel(4);
            let (_, client) = join_room(&state, code, &client_tx, ip).unwrap();
            notify_host_joined(&state, code, client.id).await;
            assert!(matches!(
                host_rx.recv().await,
                Some(PeerOutbound::Json(RelayServerMessage::PeerJoined))
            ));
            peers.push((host, client));
            sockets.push((host_rx, client_rx));
        }
        assert!(matches!(
            join_room(&state, code, &tx, ip),
            Err(RelayError::RoomFull)
        ));
        let payload = Bytes::from_static(b"encrypted payload");
        forward_to_peer(
            &state,
            code,
            peers[1].0.id,
            Role::Host,
            PeerOutbound::Payload(payload.clone()),
        )
        .await
        .unwrap();
        assert!(
            matches!(sockets[1].1.recv().await, Some(PeerOutbound::Payload(data)) if data == payload)
        );
        assert!(matches!(
            sockets[0].1.try_recv(),
            Err(mpsc::error::TryRecvError::Empty)
        ));

        leave_room(&state, code, Role::Controller, peers[0].1.id);
        assert!(matches!(
            sockets[0].0.recv().await,
            Some(PeerOutbound::Json(RelayServerMessage::PeerLeft))
        ));
        assert!(peer_is_present(
            &state,
            code,
            Role::Controller,
            peers[1].1.id
        ));
        assert!(target_peer(&state, code, Role::Host, peers[0].0.id).is_none());
        let (new_tx, _new_rx) = mpsc::channel(4);
        let (_, new_host) = attach_host(&state, code, &new_tx, ip, &token, 0).unwrap();
        let (_, new_client) = join_room(&state, code, &tx, ip).unwrap();
        assert_eq!(
            target_peer(&state, code, Role::Controller, new_client.id)
                .unwrap()
                .id,
            new_host.id
        );
        leave_room(&state, code, Role::Host, supervisor.id);
        assert!(matches!(
            sockets[1].1.recv().await,
            Some(PeerOutbound::Json(RelayServerMessage::PeerLeft))
        ));
    }

    #[tokio::test]
    async fn websocket_room_lifecycle_and_payload_forwarding() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let state = AppState::new(4);
        let app = router(state);
        let server = tokio::spawn(async move {
            axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await
            .unwrap();
        });
        let url = format!("ws://{addr}/ws");

        let (mut host, _) = connect_async(&url).await.unwrap();
        send_client(
            &mut host,
            RelayClientMessage::Create {
                code: "123456789".into(),
            },
        )
        .await;
        assert!(matches!(
            recv_client(&mut host).await,
            RelayServerMessage::Created { code, .. } if code == "123456789"
        ));
        expect_no_message(&mut host, Duration::from_millis(120)).await;

        let (mut controller, _) = connect_async(&url).await.unwrap();
        send_client(
            &mut controller,
            RelayClientMessage::Join {
                code: "123 456 789".into(),
            },
        )
        .await;
        assert!(matches!(
            recv_client(&mut controller).await,
            RelayServerMessage::Joined { code } if code == "123456789"
        ));
        expect_no_message(&mut controller, Duration::from_millis(120)).await;
        assert_eq!(recv_client(&mut host).await, RelayServerMessage::PeerJoined);
        expect_no_message(&mut host, Duration::from_millis(120)).await;

        send_client(
            &mut controller,
            RelayClientMessage::Payload {
                data: vec![1, 2, 3, 4],
            },
        )
        .await;
        assert_eq!(
            recv_client(&mut host).await,
            RelayServerMessage::Payload {
                data: vec![1, 2, 3, 4]
            }
        );
        send_client(
            &mut host,
            RelayClientMessage::Payload {
                data: vec![9, 8, 7],
            },
        )
        .await;
        assert_eq!(
            recv_client(&mut controller).await,
            RelayServerMessage::Payload {
                data: vec![9, 8, 7]
            }
        );

        server.abort();
    }

    #[tokio::test]
    async fn health_reports_optional_p2p_rendezvous() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let p2p = RendezvousServer::bind(
            "127.0.0.1:0".parse().unwrap(),
            ServerConfig {
                max_rooms: 7,
                ..ServerConfig::default()
            },
        )
        .await
        .unwrap();
        let app = router(AppState::with_p2p(4, Some(p2p)));
        let server = tokio::spawn(async move {
            axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await
            .unwrap();
        });

        let body: serde_json::Value = reqwest::get(format!("http://{addr}/health"))
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(body["service"], "aurora-server");
        assert_eq!(body["p2p"]["enabled"], true);
        assert_eq!(body["p2p"]["max_rooms"], 7);
        assert_eq!(body["p2p"]["rooms"], 0);
        server.abort();
    }

    #[tokio::test]
    async fn websocket_rejects_missing_room_and_third_participant() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = router(AppState::new(4));
        let server = tokio::spawn(async move {
            axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await
            .unwrap();
        });
        let url = format!("ws://{addr}/ws");

        let (mut missing, _) = connect_async(&url).await.unwrap();
        send_client(
            &mut missing,
            RelayClientMessage::Join {
                code: "123456789".into(),
            },
        )
        .await;
        assert_eq!(
            recv_client(&mut missing).await,
            RelayServerMessage::Error {
                error: RelayError::RoomMissing
            }
        );

        let (mut host, _) = connect_async(&url).await.unwrap();
        send_client(
            &mut host,
            RelayClientMessage::Create {
                code: "123456789".into(),
            },
        )
        .await;
        let _ = recv_client(&mut host).await;
        let (mut controller, _) = connect_async(&url).await.unwrap();
        send_client(
            &mut controller,
            RelayClientMessage::Join {
                code: "123456789".into(),
            },
        )
        .await;
        let _ = recv_client(&mut controller).await;
        let (mut third, _) = connect_async(&url).await.unwrap();
        send_client(
            &mut third,
            RelayClientMessage::Join {
                code: "123456789".into(),
            },
        )
        .await;
        assert_eq!(
            recv_client(&mut third).await,
            RelayServerMessage::Error {
                error: RelayError::RoomFull
            }
        );
        server.abort();
    }

    #[tokio::test]
    async fn sustained_frame_chunks_are_not_rate_limited() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = router(AppState::new(4));
        let server = tokio::spawn(async move {
            axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await
            .unwrap();
        });
        let url = format!("ws://{addr}/ws");

        let (mut host, _) = connect_async(&url).await.unwrap();
        send_client(
            &mut host,
            RelayClientMessage::Create {
                code: "123456789".into(),
            },
        )
        .await;
        assert!(matches!(
            recv_client(&mut host).await,
            RelayServerMessage::Created { .. }
        ));

        let (mut controller, _) = connect_async(&url).await.unwrap();
        send_client(
            &mut controller,
            RelayClientMessage::Join {
                code: "123456789".into(),
            },
        )
        .await;
        assert!(matches!(
            recv_client(&mut controller).await,
            RelayServerMessage::Joined { .. }
        ));
        assert_eq!(recv_client(&mut host).await, RelayServerMessage::PeerJoined);

        let chunk = vec![7_u8; 50 * 1024];
        let chunk_len = chunk.len();
        let observer = tokio::spawn(async move {
            for _ in 0..120 {
                assert!(matches!(
                    recv_client(&mut host).await,
                    RelayServerMessage::Payload { data } if data.len() == chunk_len
                ));
            }
        });
        for _ in 0..120 {
            send_client(
                &mut controller,
                RelayClientMessage::Payload {
                    data: chunk.clone(),
                },
            )
            .await;
        }
        observer.await.unwrap();

        server.abort();
    }

    #[tokio::test]
    async fn slow_peer_backpressures_instead_of_dropping_frame_chunks() {
        let state = AppState::new(2);
        let ip = "127.0.0.1".parse().unwrap();
        let (host_tx, _host_rx) = mpsc::channel(8);
        let (controller_tx, mut controller_rx) = mpsc::channel(1);
        let (code, host) = create_room(&state, "123-456-789", &host_tx, ip).unwrap();
        let (_, _controller) = join_room(&state, "123-456-789", &controller_tx, ip).unwrap();

        let producer = tokio::spawn(async move {
            for marker in 0_u8..3 {
                forward_to_peer(
                    &state,
                    &code,
                    host.id,
                    Role::Host,
                    PeerOutbound::Payload(Bytes::from(vec![marker; 50 * 1024])),
                )
                .await
                .unwrap();
            }
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(
            !producer.is_finished(),
            "relay must wait for queue space instead of dropping a chunk"
        );

        for marker in 0_u8..3 {
            let message = tokio::time::timeout(Duration::from_secs(2), controller_rx.recv())
                .await
                .expect("slow peer should eventually receive every chunk")
                .expect("controller queue closed");
            let PeerOutbound::Payload(data) = message else {
                panic!("expected a forwarded video payload");
            };
            assert_eq!(data.len(), 50 * 1024);
            assert!(
                data.iter().all(|byte| *byte == marker),
                "chunks arrived out of order or one was dropped"
            );
        }
        producer.await.unwrap();
    }

    async fn spawn_http_server(state: AppState) -> (SocketAddr, tokio::task::JoinHandle<()>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = router(state);
        let server = tokio::spawn(async move {
            axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await
            .unwrap();
        });
        (addr, server)
    }

    #[tokio::test]
    async fn web_console_and_browser_assets_are_served_same_origin() {
        let (addr, server) = spawn_http_server(AppState::new(4)).await;

        for path in ["/", "/admin", "/app"] {
            let response = reqwest::get(format!("http://{addr}{path}")).await.unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let headers = response.headers();
            assert_eq!(
                headers
                    .get("x-frame-options")
                    .and_then(|value| value.to_str().ok()),
                Some("DENY")
            );
            assert_eq!(
                headers
                    .get(header::X_CONTENT_TYPE_OPTIONS)
                    .and_then(|value| value.to_str().ok()),
                Some("nosniff")
            );
            assert!(headers
                .get("content-security-policy")
                .and_then(|value| value.to_str().ok())
                .unwrap_or_default()
                .contains("frame-ancestors 'none'"));
            assert_eq!(
                headers
                    .get(header::CACHE_CONTROL)
                    .and_then(|value| value.to_str().ok()),
                Some("no-store")
            );
            assert!(response
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
                .unwrap_or_default()
                .starts_with("text/html"));
            let body = response.text().await.unwrap();
            assert!(body.contains("Aurora Desk"));
            if path == "/app" {
                assert!(body.contains("Firefox"));
                assert!(body.contains("Safari 未实机"));
            }
        }

        let css = reqwest::get(format!("http://{addr}/assets/app.css"))
            .await
            .unwrap();
        assert!(css
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .starts_with("text/css"));
        let css = css.text().await.unwrap();
        assert!(!css.contains("@import"));
        assert!(css.contains("[hidden]"));
        assert!(css.contains("display: none !important"));

        let js = reqwest::get(format!("http://{addr}/assets/app.js"))
            .await
            .unwrap();
        assert!(js
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .starts_with("application/javascript"));
        let js = js.text().await.unwrap();
        assert!(js.contains("aurora_core.wasm"));
        assert!(js.contains("textContent") || js.contains("textContent"));
        assert!(!js.contains("innerHTML"));
        assert!(js.contains("expectedCode"));
        assert!(js.contains("session_code"));

        let admin_js = reqwest::get(format!("http://{addr}/assets/admin.js"))
            .await
            .unwrap();
        assert!(admin_js
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .starts_with("application/javascript"));
        let admin_js = admin_js.text().await.unwrap();
        assert!(admin_js.contains("/api/admin/session"));
        assert!(admin_js.contains("/api/admin/overview"));
        assert!(admin_js.contains("aurora.admin.handoff"));
        assert!(!admin_js.contains("innerHTML"));

        let wasm = reqwest::get(format!("http://{addr}/assets/aurora_core.wasm"))
            .await
            .unwrap();
        assert_eq!(
            wasm.headers()
                .get(header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok()),
            Some("application/wasm")
        );
        let wasm = wasm.bytes().await.unwrap();
        assert!(wasm.len() > 100_000);
        assert_eq!(&wasm[..4], b"\0asm");

        let missing = reqwest::get(format!("http://{addr}/assets/..%2Fsecret"))
            .await
            .unwrap();
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);

        server.abort();
    }

    #[tokio::test]
    async fn pwa_manifest_service_worker_and_icons_are_served_same_origin() {
        let (addr, server) = spawn_http_server(AppState::new(4)).await;

        let manifest = reqwest::get(format!("http://{addr}/manifest.webmanifest"))
            .await
            .unwrap();
        assert_eq!(manifest.status(), StatusCode::OK);
        assert!(manifest
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .starts_with("application/manifest+json"));
        let manifest: serde_json::Value = manifest.json().await.unwrap();
        assert_eq!(manifest["name"], "Aurora Desk");
        assert_eq!(manifest["start_url"], "/app");
        assert_eq!(manifest["display"], "standalone");
        let icons = manifest["icons"].as_array().expect("icons is an array");
        assert!(icons.len() >= 2);
        assert!(icons.iter().any(|entry| entry["purpose"] == "maskable"));

        let worker = reqwest::get(format!("http://{addr}/sw.js")).await.unwrap();
        assert_eq!(worker.status(), StatusCode::OK);
        assert!(worker
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .starts_with("text/javascript"));
        let worker = worker.text().await.unwrap();
        assert!(worker.contains("aurora-web-v2"));
        assert!(worker.contains("/app"));
        assert!(worker.contains("/assets/aurora_core.wasm"));

        for name in [
            "icon-192.png",
            "icon-512.png",
            "icon-maskable-512.png",
            "apple-touch-icon-180.png",
        ] {
            let response = reqwest::get(format!("http://{addr}/assets/icons/{name}"))
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK, "icon {name}");
            assert_eq!(
                response
                    .headers()
                    .get(header::CONTENT_TYPE)
                    .and_then(|value| value.to_str().ok()),
                Some("image/png"),
                "content type for icon {name}",
            );
            let bytes = response.bytes().await.unwrap();
            assert_eq!(&bytes[..4], b"\x89PNG", "PNG magic for icon {name}");
        }

        let unknown = reqwest::get(format!("http://{addr}/assets/icons/unknown.png"))
            .await
            .unwrap();
        assert_eq!(unknown.status(), StatusCode::NOT_FOUND);

        let favicon = reqwest::get(format!("http://{addr}/favicon.ico"))
            .await
            .unwrap();
        assert_eq!(favicon.status(), StatusCode::OK);
        assert_eq!(
            favicon
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok()),
            Some("image/png"),
        );

        let app = reqwest::get(format!("http://{addr}/app")).await.unwrap();
        let html = app.text().await.unwrap();
        assert!(html.contains("manifest.webmanifest"));
        assert!(html.contains("apple-mobile-web-app-capable"));
        assert!(html.contains("apple-touch-icon"));
        assert!(html.contains("kb-button"));
        assert!(html.contains("touch-hints"));

        server.abort();
    }

    #[test]
    fn browser_websocket_origins_are_same_origin_unless_allowlisted() {
        let mut headers = HeaderMap::new();
        assert!(websocket_origin_allowed(&headers, &[]));

        headers.insert(header::HOST, HeaderValue::from_static("desk.example.com"));
        headers.insert(
            header::ORIGIN,
            HeaderValue::from_static("https://desk.example.com"),
        );
        assert!(websocket_origin_allowed(&headers, &[]));

        headers.insert(
            header::ORIGIN,
            HeaderValue::from_static("https://evil.example"),
        );
        assert!(!websocket_origin_allowed(&headers, &[]));
        assert!(websocket_origin_allowed(
            &headers,
            &["https://evil.example".to_string()]
        ));

        headers.insert(header::HOST, HeaderValue::from_static("127.0.0.1:17965"));
        headers.insert(
            header::ORIGIN,
            HeaderValue::from_static("http://127.0.0.1:17965"),
        );
        assert!(websocket_origin_allowed(&headers, &[]));

        headers.insert(
            header::ORIGIN,
            HeaderValue::from_static("http://127.0.0.1:18000"),
        );
        assert!(!websocket_origin_allowed(&headers, &[]));

        headers.insert(header::HOST, HeaderValue::from_static("desk.example.com"));
        headers.insert(
            header::ORIGIN,
            HeaderValue::from_static("https://desk.example.com:443"),
        );
        assert!(websocket_origin_allowed(&headers, &[]));
    }

    #[tokio::test]
    async fn status_endpoint_reports_counts_without_room_codes_or_secrets() {
        let state = AppState::new(4);
        let (host_tx, _host_rx) = mpsc::channel(8);
        let (ctrl_tx, _ctrl_rx) = mpsc::channel(8);
        let ip: IpAddr = "127.0.0.1".parse().unwrap();
        create_room(&state, "123456789", &host_tx, ip).unwrap();
        join_room(&state, "123456789", &ctrl_tx, ip).unwrap();
        let (addr, server) = spawn_http_server(state).await;

        let response = reqwest::get(format!("http://{addr}/api/status"))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = response.text().await.unwrap();
        assert!(!body.contains("123456789"));
        assert!(!body.to_lowercase().contains("password"));
        assert!(!body.to_lowercase().contains("psk"));
        let status: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(status["service"], "aurora-server");
        assert_eq!(status["protocol"], PROTOCOL_VERSION);
        assert_eq!(status["rooms"], 1);
        assert_eq!(status["max_rooms"], 4);
        assert_eq!(status["hosts"], 1);
        assert_eq!(status["controllers"], 1);
        assert_eq!(status["p2p"]["enabled"], false);
        assert!(status["uptime_secs"].as_u64().is_some());
        assert!(status["last_activity_secs"].as_u64().is_some());

        let info: serde_json::Value = reqwest::get(format!("http://{addr}/api/info"))
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(info["service"], "aurora-server");
        assert_eq!(info["protocol"], PROTOCOL_VERSION);

        server.abort();
    }

    fn admin_state(max_rooms: usize) -> AppState {
        AppState::with_admin(
            max_rooms,
            AdminAuth::enabled("operator".into(), "correct horse battery staple".into()),
        )
    }

    async fn login_admin(
        client: &reqwest::Client,
        addr: SocketAddr,
        username: &str,
        password: &str,
    ) -> (StatusCode, Option<String>) {
        let response = client
            .post(format!("http://{addr}/api/admin/login"))
            .json(&serde_json::json!({
                "username": username,
                "password": password,
            }))
            .send()
            .await
            .unwrap();
        let status = response.status();
        let cookie = response
            .headers()
            .get(header::SET_COOKIE)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.split(';').next())
            .map(str::to_string);
        (status, cookie)
    }

    #[tokio::test]
    async fn admin_login_protects_live_client_inventory_and_remote_handoff() {
        let state = admin_state(4);
        let (host_tx, _host_rx) = mpsc::channel(8);
        let (ctrl_tx, _ctrl_rx) = mpsc::channel(8);
        create_room(
            &state,
            "123456789",
            &host_tx,
            "203.0.113.20".parse().unwrap(),
        )
        .unwrap();
        join_room(
            &state,
            "123456789",
            &ctrl_tx,
            "203.0.113.21".parse().unwrap(),
        )
        .unwrap();
        let (waiting_tx, _waiting_rx) = mpsc::channel(8);
        create_room(
            &state,
            "987654321",
            &waiting_tx,
            "203.0.113.22".parse().unwrap(),
        )
        .unwrap();
        let (addr, server) = spawn_http_server(state).await;
        let client = reqwest::Client::new();

        let unauthorized = client
            .get(format!("http://{addr}/api/admin/overview"))
            .send()
            .await
            .unwrap();
        assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);

        let (status, _) = login_admin(&client, addr, "operator", "wrong password value").await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);

        let (status, cookie) =
            login_admin(&client, addr, "operator", "correct horse battery staple").await;
        assert_eq!(status, StatusCode::OK);
        let cookie = cookie.expect("admin session cookie");
        assert!(cookie.starts_with("aurora_admin_session="));
        assert!(!cookie.to_lowercase().contains("password"));

        let overview = client
            .get(format!("http://{addr}/api/admin/overview"))
            .header(header::COOKIE, &cookie)
            .send()
            .await
            .unwrap();
        assert_eq!(overview.status(), StatusCode::OK);
        assert_eq!(
            overview
                .headers()
                .get(header::CACHE_CONTROL)
                .and_then(|value| value.to_str().ok()),
            Some("no-store, private")
        );
        let set_cookie = overview
            .headers()
            .get(header::SET_COOKIE)
            .and_then(|value| value.to_str().ok())
            .unwrap();
        assert!(set_cookie.contains("HttpOnly"));
        assert!(set_cookie.contains("SameSite=Strict"));
        let body = overview.text().await.unwrap();
        assert!(body.contains("123456789"));
        assert!(!body.to_lowercase().contains("password"));
        let value: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(value["status"]["hosts"], 2);
        assert_eq!(value["status"]["controllers"], 1);
        let sessions = value["sessions"].as_array().unwrap();
        assert_eq!(sessions.len(), 2);
        let connected = sessions
            .iter()
            .find(|session| session["session_code"] == "123456789")
            .unwrap();
        assert_eq!(connected["can_control"], false);
        assert_eq!(connected["host"]["ip"], "203.0.113.20");
        assert_eq!(connected["controller"]["ip"], "203.0.113.21");
        let waiting = sessions
            .iter()
            .find(|session| session["session_code"] == "987654321")
            .unwrap();
        assert_eq!(waiting["can_control"], true);
        assert_eq!(waiting["host"]["ip"], "203.0.113.22");
        assert!(waiting["controller"].is_null());

        let logout = client
            .post(format!("http://{addr}/api/admin/logout"))
            .header(header::COOKIE, &cookie)
            .send()
            .await
            .unwrap();
        assert_eq!(logout.status(), StatusCode::OK);
        assert!(logout
            .headers()
            .get(header::SET_COOKIE)
            .and_then(|value| value.to_str().ok())
            .unwrap()
            .contains("Max-Age=0"));
        let after_logout = client
            .get(format!("http://{addr}/api/admin/overview"))
            .header(header::COOKIE, cookie)
            .send()
            .await
            .unwrap();
        assert_eq!(after_logout.status(), StatusCode::UNAUTHORIZED);

        server.abort();
    }

    #[tokio::test]
    async fn admin_session_reports_disabled_when_password_is_not_configured() {
        let (addr, server) = spawn_http_server(AppState::new(4)).await;
        let session: serde_json::Value = reqwest::get(format!("http://{addr}/api/admin/session"))
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(session["enabled"], false);
        assert_eq!(session["authenticated"], false);

        let login = reqwest::Client::new()
            .post(format!("http://{addr}/api/admin/login"))
            .json(&serde_json::json!({
                "username": "admin",
                "password": "correct horse battery staple",
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(login.status(), StatusCode::SERVICE_UNAVAILABLE);
        server.abort();
    }

    #[tokio::test]
    async fn admin_cookie_is_marked_secure_only_for_trusted_https_proxy() {
        let admin = AdminAuth::enabled("operator".into(), "correct horse battery staple".into());
        let state = AppState::build(4, true, None, admin, Vec::new());
        let (addr, server) = spawn_http_server(state).await;
        let client = reqwest::Client::new();
        let response = client
            .post(format!("http://{addr}/api/admin/login"))
            .header("x-forwarded-proto", "https")
            .json(&serde_json::json!({
                "username": "operator",
                "password": "correct horse battery staple",
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert!(response
            .headers()
            .get(header::SET_COOKIE)
            .and_then(|value| value.to_str().ok())
            .unwrap()
            .contains("Secure"));
        server.abort();
    }

    #[tokio::test]
    async fn admin_default_admin_login_and_password_change_succeed() {
        let tmp = std::env::temp_dir().join("aurora-main-test-admin-default.hash");
        let _ = std::fs::remove_file(&tmp);
        let admin = AdminAuth::with_default_password("admin".into(), tmp.clone());
        let (addr, server) = spawn_http_server(AppState::with_admin(4, admin)).await;
        let client = reqwest::Client::new();

        let (status, cookie) = login_admin(&client, addr, "admin", "admin").await;
        assert_eq!(status, StatusCode::OK);
        let cookie = cookie.expect("admin session cookie");
        let cookie_pair = cookie.split(';').next().unwrap();

        let change = client
            .post(format!("http://{addr}/api/admin/change-password"))
            .header(header::COOKIE, cookie_pair)
            .json(&serde_json::json!({
                "old_password": "admin",
                "new_password": "newpass",
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(change.status(), StatusCode::OK);

        let (old_status, _) = login_admin(&client, addr, "admin", "admin").await;
        assert_eq!(old_status, StatusCode::UNAUTHORIZED);

        let (new_status, _) = login_admin(&client, addr, "admin", "newpass").await;
        assert_eq!(new_status, StatusCode::OK);

        server.abort();
        let _ = std::fs::remove_file(&tmp);
    }

    #[tokio::test]
    async fn concurrent_status_requests_are_independent() {
        let state = AppState::new(8);
        let (host_tx, _host_rx) = mpsc::channel(8);
        create_room(
            &state,
            "123456789",
            &host_tx,
            "127.0.0.1".parse().unwrap(),
        )
        .unwrap();
        let (addr, server) = spawn_http_server(state).await;
        let mut tasks = Vec::new();
        for _ in 0..12 {
            tasks.push(tokio::spawn(async move {
                let response = reqwest::get(format!("http://{addr}/api/status"))
                    .await
                    .unwrap();
                assert_eq!(response.status(), StatusCode::OK);
                let value: serde_json::Value = response.json().await.unwrap();
                assert_eq!(value["rooms"], 1);
                assert_eq!(value["protocol"], PROTOCOL_VERSION);
            }));
        }
        for task in tasks {
            task.await.unwrap();
        }
        server.abort();
    }
}
