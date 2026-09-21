//! Minimal, read-only OSCQuery discovery service. No control/management HTTP endpoints.
use std::{net::{Ipv4Addr, SocketAddr}, time::Duration};
use async_std::{net::TcpListener, task};
use futures::future::{AbortHandle, Abortable};
use mdns_sd::{ServiceDaemon, ServiceInfo};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NetworkConfig {
    /// LAN reception is opt-in so existing desktop configs remain local.
    pub lan: bool,
    /// Empty selects the route to sender_ip (or the default IPv4 route).
    pub bind_ip: String,
    /// Required for LAN motor output; empty permits diagnostics only.
    pub sender_ip: String,
    pub receive_only: bool,
}
impl NetworkConfig {
    pub fn validate(&self) -> Result<(), String> {
        for (key, value) in [("bind_ip", &self.bind_ip), ("sender_ip", &self.sender_ip)] {
            if !value.is_empty() {
                let ip: Ipv4Addr = value.parse().map_err(|_| format!("network.{} must be an IPv4 address", key))?;
                if ip.is_unspecified() || ip.is_multicast() || ip.is_broadcast() || (self.lan && ip.is_loopback()) {
                    return Err(format!("network.{} must be a reachable unicast IPv4 address", key));
                }
            }
        }
        if !self.lan && !self.bind_ip.is_empty() && self.bind_ip != "127.0.0.1" {
            return Err("Set network.lan: true to bind a LAN address".into());
        }
        Ok(())
    }
    pub fn diagnostics_only(&self) -> bool {
        self.receive_only || (self.lan && self.sender_ip.is_empty())
    }
    pub fn accepts(&self, peer: SocketAddr) -> bool {
        if self.sender_ip.is_empty() { !self.lan || self.diagnostics_only() }
        else { self.sender_ip.parse::<std::net::IpAddr>().ok() == Some(peer.ip()) }
    }
    pub fn bind_address(&self) -> std::io::Result<Ipv4Addr> {
        self.validate().map_err(invalid)?;
        if !self.bind_ip.is_empty() { return self.bind_ip.parse().map_err(invalid); }
        if !self.lan { return Ok(Ipv4Addr::LOCALHOST); }
        // UDP connect chooses a route without sending any network traffic.
        let probe = std::net::UdpSocket::bind("0.0.0.0:0")?;
        let target = if self.sender_ip.is_empty() { "1.1.1.1" } else { &self.sender_ip };
        probe.connect(format!("{}:9", target))?;
        match probe.local_addr()?.ip() {
            std::net::IpAddr::V4(ip) if !ip.is_unspecified() && !ip.is_loopback() => Ok(ip),
            _ => Err(invalid("No LAN IPv4 route; set setup.network.bind_ip")),
        }
    }
}
fn invalid(e: impl std::fmt::Display) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidInput, e.to_string())
}

pub struct OscQuery {
    daemon: ServiceDaemon,
    services: Vec<String>,
    abort: AbortHandle,
    task: Option<task::JoinHandle<()>>,
    pub http_addr: SocketAddr,
}
impl OscQuery {
    pub async fn start(osc_addr: SocketAddr, parameters: Vec<String>) -> std::io::Result<Self> {
        let listener = TcpListener::bind((osc_addr.ip(), 0)).await?;
        let http_addr = listener.local_addr()?;
        let name = format!("GiggleTech-{}", osc_addr.port());
        let tree = address_tree(parameters);
        let host = json!({"NAME":name,"OSC_IP":osc_addr.ip().to_string(),
            "OSC_PORT":osc_addr.port(),"OSC_TRANSPORT":"UDP",
            "EXTENSIONS":{"ACCESS":true}});
        let daemon = ServiceDaemon::new().map_err(invalid)?;
        // Advertise only on the interface the listeners actually use.
        if let Err(e) = daemon.disable_interface(mdns_sd::IfKind::All)
            .and_then(|_| daemon.enable_interface(mdns_sd::IfKind::Addr(osc_addr.ip()))) {
            let _ = daemon.shutdown();
            return Err(invalid(e));
        }
        let (abort, registration) = AbortHandle::new_pair();
        let worker = task::spawn(async move {
            let _ = Abortable::new(async move {
                while let Ok((stream, _)) = listener.accept().await {
                    let tree = tree.clone();
                    let host = host.clone();
                    // One bounded connection at a time; cancellation closes active connections too.
                    let _ = async_std::future::timeout(Duration::from_secs(2), async_h1::accept(stream, move |req| {
                        let tree = tree.clone(); let host = host.clone();
                        async move { Ok(response(req, &tree, &host)) }
                    })).await;
                }
            }, registration).await;
        });
        let mut service = Self { daemon, services: vec![], abort, task: Some(worker), http_addr };
        for (kind, port) in [("_oscjson._tcp.local.", http_addr.port()), ("_osc._udp.local.", osc_addr.port())] {
            let info = ServiceInfo::new(kind, &name, &format!("giggletech-{}.local.", osc_addr.port()),
                osc_addr.ip(), port, None).map_err(invalid)?;
            service.services.push(info.get_fullname().to_string());
            service.daemon.register(info).map_err(invalid)?;
        }
        Ok(service)
    }
    pub async fn stop(mut self) {
        self.abort.abort();
        if let Some(worker) = self.task.take() { worker.await; }
        self.withdraw();
    }
    fn withdraw(&mut self) {
        for name in self.services.drain(..) {
            if let Ok(done) = self.daemon.unregister(&name) {
                let _ = done.recv_timeout(Duration::from_secs(1));
            }
        }
        if let Ok(done) = self.daemon.shutdown() { let _ = done.recv_timeout(Duration::from_secs(1)); }
    }
}
impl Drop for OscQuery {
    fn drop(&mut self) { self.abort.abort(); self.withdraw(); }
}
fn address_tree(parameters: Vec<String>) -> Value {
    let mut root = json!({"FULL_PATH":"/","CONTENTS":{"avatar":{"FULL_PATH":"/avatar","ACCESS":2,"CONTENTS":{
        "change":{"FULL_PATH":"/avatar/change","TYPE":"s","ACCESS":2},
        "parameters":{"FULL_PATH":"/avatar/parameters","CONTENTS":{}}
    }}}});
    for path in parameters {
        let mut node = &mut root;
        let mut full = String::new();
        for part in path.split('/').filter(|p| !p.is_empty()) {
            full.push('/'); full.push_str(part);
            if node.get("CONTENTS").is_none() { node["CONTENTS"] = json!({}); }
            let entries = node["CONTENTS"].as_object_mut().unwrap();
            node = entries.entry(part).or_insert_with(|| json!({"FULL_PATH":full}));
        }
        node["TYPE"] = json!("f"); node["ACCESS"] = json!(2);
    }
    root
}
fn response(req: tide::http::Request, tree: &Value, host: &Value) -> tide::http::Response {
    use tide::http::{Method, Response, StatusCode};
    if req.method() != Method::Get { return Response::new(StatusCode::MethodNotAllowed); }
    let query = req.url().query();
    let mut node = tree;
    for part in req.url().path().split('/').filter(|p| !p.is_empty()) {
        match node.get("CONTENTS").and_then(|c| c.get(part)) {
            Some(child) => node = child,
            None => return Response::new(StatusCode::NotFound),
        }
    }
    let value = match query {
        Some("HOST_INFO") if req.url().path() == "/" => host.clone(),
        None | Some("") => node.clone(),
        Some(attr) => match node.get(attr) {
            Some(value) => { let mut result = serde_json::Map::new(); result.insert(attr.into(), value.clone()); Value::Object(result) },
            None => return Response::new(StatusCode::NoContent),
        },
    };
    let mut result = Response::new(StatusCode::Ok);
    result.set_content_type(tide::http::mime::JSON);
    result.set_body(value.to_string());
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_std::io::{ReadExt, WriteExt};

    async fn get(addr: SocketAddr, path: &str) -> String {
        let mut stream = async_std::net::TcpStream::connect(addr).await.unwrap();
        stream.write_all(format!("GET {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n", path, addr).as_bytes()).await.unwrap();
        let mut body = String::new();
        async_std::future::timeout(Duration::from_secs(3), stream.read_to_string(&mut body)).await.unwrap().unwrap();
        body
    }
    #[async_std::test]
    async fn http_udp_lifecycle_and_metadata() {
        use async_osc::{OscSocket, OscPacket};
        use async_std::stream::StreamExt;
        for _ in 0..3 {
            let mut udp = OscSocket::bind("127.0.0.1:0").await.unwrap();
            let addr = udp.local_addr().unwrap();
            let q = OscQuery::start(addr, vec!["/avatar/parameters/proximity_01".into()]).await.unwrap();
            let http = q.http_addr;
            assert_eq!(q.services.len(), 2);
            assert!(q.services.iter().any(|s| s.ends_with("._oscjson._tcp.local.")));
            assert!(q.services.iter().any(|s| s.ends_with("._osc._udp.local.")));
            let host = get(http, "/?HOST_INFO").await;
            let host: Value = serde_json::from_str(host.split("\r\n\r\n").nth(1).unwrap()).unwrap();
            assert_eq!(host["OSC_PORT"], addr.port());
            assert_eq!(host["OSC_IP"], "127.0.0.1");
            assert_eq!(host["OSC_TRANSPORT"], "UDP");
            assert_eq!(host["EXTENSIONS"], json!({"ACCESS":true}));
            for path in ["/", "/avatar", "/avatar/parameters/proximity_01"] {
                let body = get(http, path).await;
                assert!(body.starts_with("HTTP/1.1 200"), "{}", body);
                let node: Value = serde_json::from_str(body.split("\r\n\r\n").nth(1).unwrap()).unwrap();
                assert_eq!(node["FULL_PATH"], path);
                if path != "/" { assert_eq!(node["ACCESS"], 2); }
            }
            assert!(get(http, "/missing").await.starts_with("HTTP/1.1 404"));
            assert!(get(http, "/avatar?VALUE").await.starts_with("HTTP/1.1 204"));
            let tx = OscSocket::bind("127.0.0.1:0").await.unwrap();
            tx.send_to(("/avatar/parameters/proximity_01", (0.5f32,)), addr).await.unwrap();
            let packet = async_std::future::timeout(Duration::from_secs(1), udp.next()).await.unwrap().unwrap().unwrap();
            assert!(matches!(packet.0, OscPacket::Message(_)));
            q.stop().await;
            assert!(async_std::net::TcpStream::connect(http).await.is_err());
            let _rebound_http = TcpListener::bind(http).await.unwrap();
            drop(udp);
            let _fixed_port = OscSocket::bind(addr).await.unwrap();
        }
    }
    #[test]
    fn sender_policy_and_config_roundtrip() {
        let mut config = NetworkConfig { lan: true, ..Default::default() };
        assert!(config.diagnostics_only());
        config.sender_ip = "192.168.1.20".into();
        assert!(!config.diagnostics_only());
        assert!(config.accepts("192.168.1.20:9000".parse().unwrap()));
        assert!(!config.accepts("192.168.1.21:9000".parse().unwrap()));
        config.receive_only = true;
        assert!(config.diagnostics_only());
        let copy: NetworkConfig = serde_yaml::from_str(&serde_yaml::to_string(&config).unwrap()).unwrap();
        assert_eq!(copy.sender_ip, config.sender_ip);
        config.bind_ip = "0.0.0.0".into();
        assert!(config.validate().is_err());
        config.bind_ip = "127.0.0.1".into();
        assert!(config.validate().is_err());
        assert_eq!(NetworkConfig::default().bind_address().unwrap(), Ipv4Addr::LOCALHOST);
    }
}

#[cfg(test)]
mod lan_tests {
    use super::*;
    #[async_std::test]
    #[ignore = "requires a working LAN IPv4 interface and local mDNS"]
    async fn lan_mdns_advertises_bound_ports() {
        let ip = NetworkConfig { lan: true, ..Default::default() }.bind_address().unwrap();
        for ip in [ip, Ipv4Addr::LOCALHOST] {
        let udp = async_osc::OscSocket::bind((ip, 0)).await.unwrap();
        let addr = udp.local_addr().unwrap();
        let query = OscQuery::start(addr, vec![]).await.unwrap();
        let browser = ServiceDaemon::new().unwrap();
        let mut subscriptions = Vec::new();
        for (kind, port) in [("_oscjson._tcp.local.", query.http_addr.port()), ("_osc._udp.local.", addr.port())] {
            let events = browser.browse(kind).unwrap();
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            let mut found = false;
            while std::time::Instant::now() < deadline {
                if let Ok(mdns_sd::ServiceEvent::ServiceResolved(info)) = events.recv_timeout(Duration::from_millis(500)) {
                    if info.get_fullname().starts_with(&format!("GiggleTech-{}.", addr.port())) {
                        assert_eq!(info.get_port(), port);
                        assert!(info.get_addresses().iter().any(|a| a.to_string() == ip.to_string()));
                        found = true; break;
                    }
                }
            }
            subscriptions.push((kind, events));
            assert!(found, "mDNS did not resolve {} on {}", kind, ip);
        }
        query.stop().await;
        for (kind, events) in subscriptions {
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            let mut removed = false;
            while std::time::Instant::now() < deadline {
                if let Ok(mdns_sd::ServiceEvent::ServiceRemoved(_, name)) = events.recv_timeout(Duration::from_millis(250)) {
                    if name.starts_with(&format!("GiggleTech-{}.", addr.port())) { removed = true; break; }
                }
            }
            assert!(removed, "mDNS goodbye missing for {} on {}", kind, ip);
            browser.stop_browse(kind).unwrap();
        }
        browser.shutdown().unwrap().recv_timeout(Duration::from_secs(1)).unwrap();
        }
    }
}
