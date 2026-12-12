//! 首次创建与重启恢复共用的有界生命周期入口。
use super::{
    Intent, KnownSession, Result, SessionJournal, SessionScope, SessionState, VerifiedService,
    prepare_create_with_request_id, recover,
};

#[derive(Debug, PartialEq, Eq)]
pub enum CreateOutcome {
    Known(KnownSession),
    NeedsConfirmation(Intent),
}

/// request_id 是 LocalAgent1 的原请求号。任何失联都只保留意图，不自动重发 POST。
pub fn create_or_recover(
    journal: &mut SessionJournal,
    service: &impl VerifiedService,
    scope: SessionScope,
    request_id: &str,
) -> Result<CreateOutcome> {
    if service.binding() != journal.binding()
        || service.run_epoch()
            != journal
                .recorded_epoch()?
                .as_deref()
                .ok_or("OPENCODE_RUN_EPOCH_REQUIRED")?
    {
        return Err("OPENCODE_STORE_BINDING_MISMATCH".into());
    }
    if let Some(stored) = journal.request_status(request_id)? {
        return match stored.state {
            SessionState::Known { session, .. } => Ok(CreateOutcome::Known(session)),
            SessionState::NeedsConfirmation(intent) => Ok(CreateOutcome::NeedsConfirmation(intent)),
            SessionState::Prepared(_) => {
                let state = recover(journal, &scope)?.ok_or("OPENCODE_JOURNAL_CORRUPT")?;
                match state {
                    SessionState::NeedsConfirmation(intent) => {
                        Ok(CreateOutcome::NeedsConfirmation(intent))
                    }
                    _ => Err("OPENCODE_JOURNAL_TRANSITION_INVALID".into()),
                }
            }
        };
    }
    let prepared = prepare_create_with_request_id(journal, scope, request_id)?;
    let reader = super::ReadOnlySessionClient::new(journal, service);
    let result = reader.post(prepared.request(), super::read_only::QUERY_TIMEOUT);
    match result {
        Ok(body) => prepared
            .confirm(journal, service.upstream_directory(), 200, &body)
            .map(CreateOutcome::Known),
        Err(error) => {
            // POST 没有上游幂等保证；保留原请求号供后续 getCreateStatus/私有映射对账。
            prepared.mark_unknown(journal)?;
            Err(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core_host::CoreHost;
    use crate::opencode_session::{KnownSession, ServiceStoreBinding, VerifiedService};
    use std::{
        io::{Read, Write},
        net::{Ipv4Addr, SocketAddrV4, TcpListener, TcpStream},
        path::{Path, PathBuf},
        time::Duration,
    };

    struct MockService {
        binding: ServiceStoreBinding,
        epoch: String,
        address: SocketAddrV4,
        directory: PathBuf,
    }

    impl VerifiedService for MockService {
        fn binding(&self) -> &ServiceStoreBinding {
            &self.binding
        }
        fn run_epoch(&self) -> &str {
            &self.epoch
        }
        fn address(&self) -> SocketAddrV4 {
            self.address
        }
        fn upstream_directory(&self) -> &str {
            self.directory.to_str().unwrap()
        }
        fn connect_verified(
            &self,
            _deadline: std::time::Instant,
        ) -> std::result::Result<TcpStream, String> {
            TcpStream::connect_timeout(&self.address.into(), Duration::from_secs(2))
                .map_err(|_| "OPENCODE_HTTP_ENDPOINT_INVALID".into())
        }
        fn basic_token(&self) -> &str {
            "dGVzdDp0ZXN0"
        }
    }

    fn fixture(status: u16) -> (PathBuf, ServiceStoreBinding, String, SocketAddrV4) {
        let id = uuid::Uuid::new_v4();
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("out")
            .join(format!("opencode-lifecycle-{id}"));
        std::fs::create_dir_all(&root).unwrap();
        let digest = format!("sha256:{}", "a".repeat(64));
        let binding = ServiceStoreBinding {
            local_principal_id: uuid::Uuid::new_v4().to_string(),
            local_project_id: uuid::Uuid::new_v4().to_string(),
            service_store_id: uuid::Uuid::new_v4().to_string(),
            component_version_hash: digest.clone(),
            executable_hash: digest.clone(),
            effective_config_hash: digest.clone(),
            network_policy_hash: digest.clone(),
            tool_policy_hash: digest,
        };
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = SocketAddrV4::new(Ipv4Addr::LOCALHOST, listener.local_addr().unwrap().port());
        let directory = root.join("work");
        std::fs::create_dir_all(&directory).unwrap();
        std::thread::spawn(move || respond(listener, &directory, status));
        (root, binding, uuid::Uuid::new_v4().to_string(), address)
    }

    fn respond(listener: TcpListener, directory: &Path, status: u16) {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = Vec::new();
        let mut byte = [0];
        loop {
            stream.read_exact(&mut byte).unwrap();
            request.push(byte[0]);
            if request.ends_with(b"\r\n\r\n") {
                break;
            }
        }
        let head = String::from_utf8(request.clone()).unwrap();
        let length = head
            .lines()
            .find_map(|line| line.strip_prefix("Content-Length: "))
            .unwrap()
            .parse::<usize>()
            .unwrap();
        let mut body = vec![0; length];
        stream.read_exact(&mut body).unwrap();
        assert!(head.starts_with("POST /session HTTP/1.1\r\n"));
        let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(value["permission"][0]["action"], "deny");
        let response = if status == 200 {
            serde_json::json!({
                "id":"ses_created", "directory":directory, "version":"1.3.14",
                "projectID":"prj_fixture", "slug":"slug", "title":"fixture",
                "time":{"created":1,"updated":1}
            })
            .to_string()
        } else {
            "{\"error\":\"fixture\"}".into()
        };
        let _ = write!(
            stream,
            "HTTP/1.1 {status} Rejected\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",
            response.len()
        );
    }

    #[test]
    fn create_is_durable_and_same_request_never_posts_twice() {
        let Some(bundle) = std::env::var_os("GG_TEST_NATIVE_BUNDLE") else {
            eprintln!("skipped: GG_TEST_NATIVE_BUNDLE 未设置");
            return;
        };
        let (root, binding, epoch, address) = fixture(200);
        let projects = root.join("projects");
        std::fs::create_dir_all(&projects).unwrap();
        let host = CoreHost::open(Path::new(&bundle), &projects).unwrap();
        let mut journal = SessionJournal::open(&host, &root, binding.clone()).unwrap();
        journal.begin_epoch(&epoch).unwrap();
        let service = MockService {
            binding: binding.clone(),
            epoch,
            address,
            directory: root.join("work"),
        };
        let scope = binding.session_scope(&uuid::Uuid::new_v4().to_string());
        let request = uuid::Uuid::new_v4().to_string();
        let first = create_or_recover(&mut journal, &service, scope.clone(), &request).unwrap();
        assert_eq!(
            first,
            CreateOutcome::Known(KnownSession {
                scope: scope.clone(),
                upstream_id: "ses_created".into(),
                upstream_parent_id: None,
            })
        );
        assert!(matches!(
            create_or_recover(&mut journal, &service, scope, &request).unwrap(),
            CreateOutcome::Known(_)
        ));
        assert!(
            matches!(journal.request_status(&request).unwrap().unwrap().state,
            SessionState::Known { session, .. } if session.upstream_id == "ses_created")
        );
    }

    #[test]
    fn failed_post_becomes_needs_confirmation_without_retry() {
        let Some(bundle) = std::env::var_os("GG_TEST_NATIVE_BUNDLE") else {
            eprintln!("skipped: GG_TEST_NATIVE_BUNDLE 未设置");
            return;
        };
        let (root, binding, epoch, address) = fixture(500);
        let projects = root.join("projects");
        std::fs::create_dir_all(&projects).unwrap();
        let host = CoreHost::open(Path::new(&bundle), &projects).unwrap();
        let mut journal = SessionJournal::open(&host, &root, binding.clone()).unwrap();
        journal.begin_epoch(&epoch).unwrap();
        let service = MockService {
            binding: binding.clone(),
            epoch,
            address,
            directory: root.join("work"),
        };
        let scope = binding.session_scope(&uuid::Uuid::new_v4().to_string());
        let request = uuid::Uuid::new_v4().to_string();
        assert!(create_or_recover(&mut journal, &service, scope.clone(), &request).is_err());
        assert!(matches!(
            create_or_recover(&mut journal, &service, scope, &request).unwrap(),
            CreateOutcome::NeedsConfirmation(_)
        ));
    }
    fn prompt_endpoint(
        status: u16,
    ) -> (SocketAddrV4, std::sync::mpsc::Receiver<serde_json::Value>) {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = SocketAddrV4::new(Ipv4Addr::LOCALHOST, listener.local_addr().unwrap().port());
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut byte = [0];
            while !request.ends_with(b"\r\n\r\n") {
                stream.read_exact(&mut byte).unwrap();
                request.push(byte[0]);
            }
            let head = String::from_utf8(request).unwrap();
            let length = head
                .lines()
                .find_map(|line| line.strip_prefix("Content-Length: "))
                .unwrap()
                .parse::<usize>()
                .unwrap();
            let mut body = vec![0; length];
            stream.read_exact(&mut body).unwrap();
            tx.send(serde_json::from_slice(&body).unwrap()).unwrap();
            let body = if status == 204 {
                Vec::new()
            } else {
                b"{}".to_vec()
            };
            write!(
                stream,
                "HTTP/1.1 {status} Result\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            )
            .unwrap();
            stream.write_all(&body).unwrap();
        });
        (address, rx)
    }

    #[test]
    fn prompt_204_persists_acceptance_and_cannot_be_replayed() {
        let Some(bundle) = std::env::var_os("GG_TEST_NATIVE_BUNDLE") else {
            return;
        };
        let (root, binding, epoch, create_address) = fixture(200);
        let projects = root.join("projects");
        std::fs::create_dir_all(&projects).unwrap();
        let host = CoreHost::open(Path::new(&bundle), &projects).unwrap();
        let mut journal = SessionJournal::open(&host, &root, binding.clone()).unwrap();
        journal.begin_epoch(&epoch).unwrap();
        let create_service = MockService {
            binding: binding.clone(),
            epoch: epoch.clone(),
            address: create_address,
            directory: root.join("work"),
        };
        let scope = binding.session_scope(&uuid::Uuid::new_v4().to_string());
        let CreateOutcome::Known(session) = create_or_recover(
            &mut journal,
            &create_service,
            scope,
            &uuid::Uuid::new_v4().to_string(),
        )
        .unwrap() else {
            panic!("session");
        };
        let (address, body) = prompt_endpoint(204);
        let service = MockService {
            binding,
            epoch,
            address,
            directory: root.join("work"),
        };
        let plan = super::super::prepare_prompt(
            &mut journal,
            &session,
            &uuid::Uuid::new_v4().to_string(),
            "制作一个横屏关卡",
            &uuid::Uuid::new_v4().to_string(),
            &format!("sha256:{}", "b".repeat(64)),
            &format!("sha256:{}", "c".repeat(64)),
        )
        .unwrap();
        super::super::start_prompt(&plan, &mut journal, &service).unwrap();
        let sent = body.recv().unwrap();
        assert_eq!(sent["messageID"], plan.intent.message_id);
        assert_eq!(sent["parts"][0]["text"], "制作一个横屏关卡");
        assert!(sent.get("system").is_none() && sent.get("tools").is_none());
        assert!(matches!(
            journal
                .turn_status(&plan.intent.request_id)
                .unwrap()
                .unwrap()
                .state,
            super::super::TurnState::Accepted(_)
        ));
        assert_eq!(
            super::super::start_prompt(&plan, &mut journal, &service).unwrap_err(),
            "OPENCODE_TURN_ALREADY_SUBMITTED"
        );
        match super::super::prepare_prompt(
            &mut journal,
            &session,
            &uuid::Uuid::new_v4().to_string(),
            "second",
            &uuid::Uuid::new_v4().to_string(),
            &format!("sha256:{}", "b".repeat(64)),
            &format!("sha256:{}", "c".repeat(64)),
        ) {
            Err(code) => assert_eq!(code, "OPENCODE_TURN_BUSY"),
            Ok(_) => panic!("同会话不应允许第二个活动轮次"),
        }
    }

    #[test]
    fn prompt_failure_is_unknown_and_never_retried() {
        let Some(bundle) = std::env::var_os("GG_TEST_NATIVE_BUNDLE") else {
            return;
        };
        let (root, binding, epoch, create_address) = fixture(200);
        let projects = root.join("projects");
        std::fs::create_dir_all(&projects).unwrap();
        let host = CoreHost::open(Path::new(&bundle), &projects).unwrap();
        let mut journal = SessionJournal::open(&host, &root, binding.clone()).unwrap();
        journal.begin_epoch(&epoch).unwrap();
        let create_service = MockService {
            binding: binding.clone(),
            epoch: epoch.clone(),
            address: create_address,
            directory: root.join("work"),
        };
        let scope = binding.session_scope(&uuid::Uuid::new_v4().to_string());
        let CreateOutcome::Known(session) = create_or_recover(
            &mut journal,
            &create_service,
            scope,
            &uuid::Uuid::new_v4().to_string(),
        )
        .unwrap() else {
            panic!("session");
        };
        let (address, _body) = prompt_endpoint(500);
        let service = MockService {
            binding,
            epoch,
            address,
            directory: root.join("work"),
        };
        let plan = super::super::prepare_prompt(
            &mut journal,
            &session,
            &uuid::Uuid::new_v4().to_string(),
            "hello",
            &uuid::Uuid::new_v4().to_string(),
            &format!("sha256:{}", "b".repeat(64)),
            &format!("sha256:{}", "c".repeat(64)),
        )
        .unwrap();
        assert!(super::super::start_prompt(&plan, &mut journal, &service).is_err());
        assert!(matches!(
            journal
                .turn_status(&plan.intent.request_id)
                .unwrap()
                .unwrap()
                .state,
            super::super::TurnState::Unknown(_)
        ));
        assert_eq!(
            super::super::start_prompt(&plan, &mut journal, &service).unwrap_err(),
            "OPENCODE_TURN_ALREADY_SUBMITTED"
        );
    }
}
