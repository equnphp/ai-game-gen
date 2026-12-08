//! 固定端点判定的基础用例；模拟数据不代表真实系统隔离。
use super::{TcpRow, connection_matches, listener_matches, process_matches, remaining};
use std::net::{Ipv4Addr, SocketAddrV4};
use std::time::Instant;

const LISTEN: u32 = 2;
const ESTABLISHED: u32 = 5;
const PID: u32 = 1234;

fn endpoint(port: u16) -> SocketAddrV4 {
    SocketAddrV4::new(Ipv4Addr::LOCALHOST, port)
}

fn row(state: u32, local: SocketAddrV4, remote: SocketAddrV4, owner_pid: u32) -> TcpRow {
    TcpRow {
        state,
        local_addr: u32::from_ne_bytes(local.ip().octets()),
        local_port: u32::from(local.port().to_be()),
        remote_addr: u32::from_ne_bytes(remote.ip().octets()),
        remote_port: u32::from(remote.port().to_be()),
        owner_pid,
    }
}

#[test]
fn expected_listener_and_reverse_connection_match() {
    let server = endpoint(48123);
    let client = endpoint(51234);
    assert!(listener_matches(&[row(LISTEN, server, endpoint(0), PID)], server, PID));
    assert!(connection_matches(&[row(ESTABLISHED, server, client, PID)], server, client, PID));
}

#[test]
fn listener_requires_exact_owner_and_address() {
    let server = endpoint(48123);
    let wildcard = SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, server.port());
    assert!(!listener_matches(&[], server, PID));
    assert!(!listener_matches(&[row(LISTEN, server, endpoint(0), PID + 1)], server, PID));
    assert!(!listener_matches(&[row(LISTEN, wildcard, endpoint(0), PID)], server, PID));
    assert!(!listener_matches(&[row(LISTEN, server, endpoint(0), PID)], wildcard, PID));
}

#[test]
fn ambiguous_listeners_are_rejected() {
    let server = endpoint(48123);
    let original = row(LISTEN, server, endpoint(0), PID);
    let wildcard = SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, server.port());
    assert!(!listener_matches(&[original, original], server, PID));
    assert!(!listener_matches(&[original, row(LISTEN, wildcard, endpoint(0), PID + 1)], server, PID));
    assert!(listener_matches(&[original, row(LISTEN, endpoint(48124), endpoint(0), PID)], server, PID));
}

#[test]
fn connection_requires_unique_server_side_tuple_and_pid() {
    let server = endpoint(48123);
    let client = endpoint(51234);
    let correct = row(ESTABLISHED, server, client, PID);
    assert!(!connection_matches(&[], server, client, PID));
    assert!(!connection_matches(&[row(ESTABLISHED, server, client, PID + 1)], server, client, PID));
    assert!(!connection_matches(&[row(ESTABLISHED, client, server, PID)], server, client, PID));
    assert!(!connection_matches(&[row(ESTABLISHED, server, endpoint(51235), PID)], server, client, PID));
    assert!(!connection_matches(&[correct, correct], server, client, PID));
}

#[test]
fn zero_or_non_loopback_endpoint_is_rejected() {
    let zero = endpoint(0);
    let server = endpoint(48123);
    let foreign = SocketAddrV4::new(Ipv4Addr::new(192, 0, 2, 1), 51234);
    assert!(!listener_matches(&[], zero, PID));
    assert!(!listener_matches(&[], server, 0));
    assert!(!connection_matches(&[], server, foreign, PID));
    assert!(!connection_matches(&[], server, zero, PID));
}

#[test]
fn process_identity_requires_live_job_pid_and_creation() {
    assert!(process_matches(true, true, PID, PID, 42, 42));
    assert!(!process_matches(false, true, PID, PID, 42, 42));
    assert!(!process_matches(true, false, PID, PID, 42, 42));
    assert!(!process_matches(true, true, PID, PID + 1, 42, 42));
    assert!(!process_matches(true, true, PID, PID, 42, 43));
    assert!(!process_matches(true, true, PID, PID, 0, 0));
}

#[test]
fn expired_deadline_cannot_authorize_connection() {
    assert_eq!(remaining(Instant::now()).unwrap_err(), "OPENCODE_HTTP_TIMEOUT");
}
