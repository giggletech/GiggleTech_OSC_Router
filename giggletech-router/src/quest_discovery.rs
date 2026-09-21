//! Short, on-demand OSCQuery discovery. Only verified VRChat IPv4 peers are offered.
use std::{collections::HashSet, io::Read, net::{Ipv4Addr, UdpSocket}, sync::atomic::{AtomicBool, Ordering}, time::{Duration, Instant}};
use mdns_sd::{IfKind, ScopedIp, ServiceDaemon, ServiceEvent};
use serde::{Deserialize, Serialize};

const SERVICE: &str = "_oscjson._tcp.local.";
const MAX_BODY: u64 = 65536;
static SEARCHING: AtomicBool = AtomicBool::new(false);

#[derive(Deserialize)]
pub struct Request { pub id: String, pub bind_ip: String }
#[derive(Debug, Serialize)]
pub struct Candidate { pub name: String, pub ip: String }
#[derive(Serialize)]
pub struct SearchResult { pub id: String, pub candidates: Vec<Candidate>, pub error: Option<String> }

struct SearchGuard;
impl Drop for SearchGuard {
    fn drop(&mut self) { SEARCHING.store(false, Ordering::Release); }
}
struct Discovery(ServiceDaemon);
impl Drop for Discovery {
    fn drop(&mut self) {
        let _ = self.0.stop_browse(SERVICE);
        if let Ok(done) = self.0.shutdown() { let _ = done.recv_timeout(Duration::from_secs(1)); }
    }
}

pub fn search(request: Request) -> SearchResult {
    let result = if SEARCHING.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_err() {
        Err("A search is already running. Try again in a few seconds.".to_string())
    } else {
        let _guard = SearchGuard;
        discover(&request.bind_ip)
    };
    match result {
        Ok(candidates) => SearchResult { id: request.id, candidates, error: None },
        Err(error) => {
            crate::log_ui::error(&format!("Find Quest: {}", error));
            SearchResult { id: request.id, candidates: vec![], error: Some(error) }
        }
    }
}

fn vrchat_name(name: &str) -> bool {
    name.to_ascii_lowercase().starts_with("vrchat-client-")
}

fn verify_host(client: &reqwest::blocking::Client, ip: Ipv4Addr, port: u16, timeout: Duration) -> Result<String, String> {
    let response = client.get(format!("http://{}:{}/?HOST_INFO", ip, port)).timeout(timeout)
        .send().map_err(|e| e.to_string())?.error_for_status().map_err(|e| e.to_string())?;
    let mut body = Vec::new();
    response.take(MAX_BODY + 1).read_to_end(&mut body).map_err(|e| e.to_string())?;
    if body.len() as u64 > MAX_BODY { return Err("OSCQuery response too large".into()); }
    let info: serde_json::Value = serde_json::from_slice(&body).map_err(|e| e.to_string())?;
    let name = info["NAME"].as_str().unwrap_or("");
    let port = info["OSC_PORT"].as_u64().unwrap_or(0);
    if !vrchat_name(name) || name.len() > 256 || !(1..=65535).contains(&port)
        || info["OSC_TRANSPORT"].as_str().unwrap_or("UDP") != "UDP" {
        return Err("Service did not identify itself as VRChat over UDP".into());
    }
    Ok(name.to_string())
}

fn discover(bind_ip: &str) -> Result<Vec<Candidate>, String> {
    let bind = if bind_ip.trim().is_empty() { None } else {
        let ip = bind_ip.trim().parse::<Ipv4Addr>().map_err(|_| "Computer IP must be a local IPv4 address, or blank.".to_string())?;
        if ip.is_unspecified() || ip.is_loopback() || ip.is_multicast() { return Err("Choose your computer's Wi-Fi / Ethernet IP, or leave it blank.".into()); }
        UdpSocket::bind((ip, 0)).map_err(|_| "Computer IP is not available on this computer.".to_string())?;
        Some(ip)
    };
    let discovery = Discovery(ServiceDaemon::new().map_err(|e| format!("mDNS unavailable: {}", e))?);
    if let Some(ip) = bind {
        discovery.0.disable_interface(IfKind::All).map_err(|e| e.to_string())?;
        discovery.0.enable_interface(IfKind::Addr(ip.into())).map_err(|e| e.to_string())?;
    }
    discovery.0.disable_interface(vec![IfKind::LoopbackV4, IfKind::LoopbackV6]).map_err(|e| e.to_string())?;
    let monitor = discovery.0.monitor().map_err(|e| e.to_string())?;
    let receiver = discovery.0.browse(SERVICE).map_err(|e| format!("mDNS browse failed: {}", e))?;
    let client = reqwest::blocking::Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none())
        .build().map_err(|e| e.to_string())?;
    let deadline = Instant::now() + Duration::from_secs(6);
    let mut checked = HashSet::new();
    let mut peers = Vec::new();
    let mut failures = 0;
    while Instant::now() < deadline {
        while let Ok(event) = monitor.try_recv() {
            if let mdns_sd::DaemonEvent::Error(error) = event { return Err(format!("mDNS: {}", error)); }
        }
        let wait = deadline.saturating_duration_since(Instant::now()).min(Duration::from_millis(100));
        if let Ok(ServiceEvent::ServiceResolved(service)) = receiver.recv_timeout(wait) {
            if !vrchat_name(&service.fullname) { continue; }
            for address in &service.addresses {
                let ip = match address { ScopedIp::V4(v4) => *v4.addr(), _ => continue };
                if ip.is_loopback() || ip.is_unspecified() || ip.is_multicast() || ip.is_broadcast()
                    || UdpSocket::bind((ip, 0)).is_ok() { continue; }
                if checked.len() >= 32 || !checked.insert((ip, service.port)) { continue; }
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() { break; }
                match verify_host(&client, ip, service.port, remaining.min(Duration::from_millis(700))) {
                    Ok(name) => {
                        if !peers.iter().any(|peer: &Candidate| peer.ip == ip.to_string()) {
                            peers.push(Candidate { name, ip: ip.to_string() });
                        }
                    }
                    Err(e) => {
                        failures += 1;
                        crate::log_ui::error(&format!("Find Quest: could not verify {}:{}: {}", ip, service.port, e));
                    }
                }
            }
        }
    }
    if peers.is_empty() && failures > 0 {
        return Err("VRChat was advertised but could not be reached. Check Wi-Fi / firewall settings, or enter the Quest IP manually.".into());
    }
    peers.sort_by(|a, b| a.ip.cmp(&b.ip));
    Ok(peers)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Write, net::TcpListener, thread};
    fn check_response(status: &str, body: &str) -> Result<String, String> {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let response = format!("HTTP/1.1 {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", status, body.len(), body);
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            let mut request = [0; 2048];
            let n = stream.read(&mut request).unwrap();
            assert!(String::from_utf8_lossy(&request[..n]).starts_with("GET /?HOST_INFO "));
            let _ = stream.write_all(response.as_bytes());
        });
        let client = reqwest::blocking::Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none()).build().unwrap();
        let result = verify_host(&client, Ipv4Addr::LOCALHOST, port, Duration::from_secs(2));
        server.join().unwrap();
        result
    }
    #[test]
    fn verifies_vrchat_host_info_over_http() {
        assert_eq!(check_response("200 OK", r#"{"NAME":"VRChat-Client-AB12","OSC_PORT":9000,"OSC_TRANSPORT":"UDP"}"#).unwrap(), "VRChat-Client-AB12");
        assert!(check_response("200 OK", r#"{"NAME":"GiggleTech","OSC_PORT":9000}"#).is_err());
        assert!(check_response("200 OK", r#"{"NAME":"VRChat-Client-test","OSC_PORT":0}"#).is_err());
        assert!(check_response("200 OK", r#"{"NAME":"VRChat-Client-test","OSC_PORT":9000,"OSC_TRANSPORT":"TCP"}"#).is_err());
        assert!(check_response("200 OK", "invalid JSON").is_err());
        assert!(check_response("404 Not Found", "{}").is_err());
        assert!(check_response("200 OK", &" ".repeat(MAX_BODY as usize + 1)).is_err());
    }
    #[test]
    fn rejects_unrelated_service_names_and_invalid_interface() {
        assert!(vrchat_name("VRChat-Client-AB12._oscjson._tcp.local."));
        assert!(!vrchat_name("Another-VRChat-Client-AB12"));
        assert!(discover("invalid").is_err());
        assert!(discover("127.0.0.1").is_err());
    }
}
