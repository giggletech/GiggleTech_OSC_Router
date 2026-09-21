//! Router lifecycle: run OSC loop and reload when config is saved.

use std::sync::atomic::{AtomicBool, Ordering};

static SHUTDOWN: AtomicBool = AtomicBool::new(false);

pub fn is_shutting_down() -> bool { SHUTDOWN.load(Ordering::SeqCst) }

pub fn request_shutdown() {
  SHUTDOWN.store(true, Ordering::SeqCst);
  send_restart_signal();
}

static QUIET_RESTART: AtomicBool = AtomicBool::new(false);
use std::sync::Mutex;

use async_osc::{prelude::*, OscPacket, OscType, Result};
use async_std::{
  channel::{self, Receiver, Sender},
  stream::StreamExt,
  sync::Arc,
  task,
};
use futures::{FutureExt, select};
use once_cell::sync::OnceCell;

use crate::config;
use crate::device_ping;
use crate::giggletech_osc;
use crate::device_test;
use crate::handle_proximity_parameter;
use crate::log_ui;
use crate::osc_timeout;
use crate::vrc_osc;
static RESTART_TX: OnceCell<Mutex<Option<Sender<()>>>> = OnceCell::new();

/// Register the channel used to request a config reload. Call once before `run_giggletech_loop`.
pub fn init_restart_channel() -> Receiver<()> {
  let (tx, rx) = channel::bounded(1);
  let _ = RESTART_TX.set(Mutex::new(Some(tx)));
  rx
}

/// Ask the router to stop the current session and reload `config.yml`.
pub fn request_restart() {
  QUIET_RESTART.store(false, Ordering::SeqCst);
  send_restart_signal();
}

/// Reload `config.yml` without printing the full startup banner (e.g. max-speed slider save).
pub fn request_restart_quiet() {
  QUIET_RESTART.store(true, Ordering::SeqCst);
  send_restart_signal();
}

fn send_restart_signal() {
  if let Some(mutex) = RESTART_TX.get() {
    if let Ok(guard) = mutex.lock() {
      if let Some(tx) = guard.as_ref() {
        let _ = tx.try_send(());
      }
    }
  }
}

/// Runs the router until the process exits. Restarts automatically when `request_restart` is called.
pub async fn run_giggletech_loop(restart_rx: Receiver<()>) -> Result<()> {
  giggletech_osc::start_connection_manager().await;

  loop {
    if is_shutting_down() { break; }
    match run_giggletech_session(&restart_rx).await {
      Ok(true) => {
        if !QUIET_RESTART.load(Ordering::SeqCst) {
          log_ui::status("Restarting with updated configuration...");
        }
        while restart_rx.try_recv().is_ok() {}
      }
      Ok(false) => break,
      Err(e) => return Err(e),
    }
  }

  Ok(())
}

/// One router session. Returns `Ok(true)` when reload was requested.
async fn run_giggletech_session(restart_rx: &Receiver<()>) -> Result<bool> {
  giggletech_osc::set_output_enabled(false).await;
  device_test::drain_test_commands().await;

  let quiet_reload = QUIET_RESTART.swap(false, Ordering::SeqCst);

  if !quiet_reload {
    log_ui::status("Loading configuration...");
  }

  let config_path = config::config_file_path();
  if !config_path.exists() {
    let error_msg = format!("Configuration file not found: {}", config_path.display());
    log_ui::error(&error_msg);
    return Err(async_osc::Error::Io(std::io::Error::new(
      std::io::ErrorKind::NotFound,
      error_msg,
    )));
  }

  let (global_config, devices) = match if quiet_reload {
    config::load_config_quiet()
  } else {
    config::load_config()
  } {
    Ok(config) => config,
    Err(e) => {
      let error_msg = format!("Config file error: {}", e);
      log_ui::error(&error_msg);
      return Err(async_osc::Error::Io(std::io::Error::new(
        std::io::ErrorKind::InvalidData,
        error_msg,
      )));
    }
  };

  run_configured_session(restart_rx, global_config, devices).await
}

async fn run_configured_session(
  restart_rx: &Receiver<()>,
  global_config: config::GlobalConfig,
  mut devices: Vec<config::DeviceConfig>,
) -> Result<bool> {
  let session_alive = Arc::new(AtomicBool::new(true));
  let running = Arc::new(AtomicBool::new(false));
  let timeout = global_config.timeout;

  // Let the output window motor bars reflect the actual motor TX we send to each device.
  // This covers stop/timeout/test paths (anything that uses `giggletech_osc::send_data`).
  log_ui::set_motor_ui_devices(
    devices
      .iter()
      .map(|d| {
        // Match the actual integer TX rounding used by motor output.
        let max_tx = (d.max_speed as f32 * 0.66 * d.speed_scale * 255.0).round();
        (d.device_uri.to_string(), d.proximity_parameter.as_ref().clone(), max_tx)
      })
      .collect(),
  );

  let ip = global_config.network.bind_address()?;
  let query_mode = global_config.port_rx.eq_ignore_ascii_case("OSCQuery");
  let port = if query_mode { 0 } else {
    global_config.port_rx.parse::<u16>().map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?
  };
  let mut rx_socket = giggletech_osc::setup_rx_socket(&ip.to_string(), port).await?;
  let bound = rx_socket.local_addr()?;
  let query = if query_mode {
    let params = devices.iter().flat_map(|d| std::iter::once(d.proximity_parameter.to_string())
      .chain(d.max_speed_parameter.iter().map(|p| p.to_string()))).collect();
    Some(crate::oscquery::OscQuery::start(bound, params).await?)
  } else { None };
  if let Some(q) = &query { log_ui::status(&format!("GiggleTech OSCQuery HTTP http://{}/ (advertised OSC UDP {})", q.http_addr, bound)); }
  let receive_only = global_config.network.diagnostics_only();
  crate::osc_debug::start(bound, &global_config.network.sender_ip, !receive_only);
  log_ui::status(&format!("OSC receiver {} | sender {} | {}", bound,
    if global_config.network.sender_ip.is_empty() { "any (local desktop or LAN diagnostics)" } else { &global_config.network.sender_ip },
    if receive_only { "RECEIVE ONLY: all motor output suppressed" } else { "motor output enabled" }));
  if global_config.network.lan { log_ui::status("Quest online-status feedback is not implemented; desktop replies disabled in LAN mode."); }
  let ping_interval_ms = online_monitor_interval_ms(&global_config);
  device_ping::monitor().sync_ips(devices.iter().map(|d| d.device_uri.as_ref().clone()));
  device_ping::monitor().set_interval_ms(ping_interval_ms);
  let online_task = if global_config.network.lan { None } else {
    spawn_online_monitor(session_alive.clone(), &global_config, &devices, ping_interval_ms)
  };
  let mut timeout_tasks = Vec::new();
  osc_timeout::DEVICE_LAST_SIGNAL_TIME.lock().unwrap().clear();
  giggletech_osc::set_output_enabled(!receive_only).await;
  device_test::enable_tests(!receive_only);

  for device in devices.iter() {
    let device_ip = device.device_uri.clone();
    let alive = session_alive.clone();
    timeout_tasks.push(task::spawn(async move {
      if let Err(e) = osc_timeout::osc_timeout(&device_ip, timeout, alive).await {
        log_ui::error(&format!("Timeout error for device {}: {}", device_ip, e));
      }
    }));
  }

  log_ui::status(&format!(
    "Listening for OSC on port {} (timeout {}s)",
    bound.port(), timeout
  ));

  let mut should_restart = false;

  let mut rx_count = 0u64;
  let mut last_log = std::time::Instant::now() - std::time::Duration::from_secs(2);
  let mut session_error = None;
  let mut latest_rx: Option<String> = None;
  let mut diagnostic_tick = Box::pin(task::sleep(std::time::Duration::from_millis(500)));
  loop {
    select! {
      _ = diagnostic_tick.as_mut().fuse() => {
        if let Some(line) = latest_rx.take() { log_ui::status(&line); }
        diagnostic_tick = Box::pin(task::sleep(std::time::Duration::from_millis(500)));
      }
      _ = restart_rx.recv().fuse() => {
        should_restart = !SHUTDOWN.load(Ordering::SeqCst);
        break;
      }
      packet = rx_socket.next().fuse() => {
        match packet {
          None => break,
          Some(Ok((packet, peer_addr))) => {
            // Decoder preflight bounds depth and count before constructing packets.
            let mut pending = vec![packet];
            while let Some(packet) = pending.pop() {
              match packet {
                OscPacket::Bundle(bundle) => pending.extend(bundle.content.into_iter().rev()),
                OscPacket::Message(message) => {
                  rx_count += 1;
                  let accepted = global_config.network.accepts(peer_addr);
                  crate::osc_debug::record(&message, peer_addr, accepted);
                  latest_rx = Some(format!("OSC RX #{} from {} {} {:?}{}", rx_count, peer_addr,
                    message.addr.chars().take(160).collect::<String>(), message.args.iter().take(1).map(|v| format!("{:?}", v).chars().take(120).collect::<String>()).collect::<Vec<_>>(),
                    if accepted { "" } else { " [sender rejected]" }));
                  if accepted {
                    if let Err(e) = process_osc_packet(OscPacket::Message(message), &global_config, &mut devices, running.clone()).await {
                      session_error = Some(e); break;
                    }
                  }
                }
              }
            }
            if session_error.is_some() { break; }
          }
          Some(Err(async_osc::Error::Io(e))) => { session_error = Some(e.into()); break; }
          Some(Err(_)) => {
            crate::osc_debug::invalid_packet();
            if last_log.elapsed() >= std::time::Duration::from_secs(1) {
              log_ui::error("Dropped invalid or oversized OSC packet (at most one report per second)"); last_log = std::time::Instant::now();
            }
          }
        }
      }
    }
  }

  if let Some(line) = latest_rx.take() { log_ui::status(&line); }
  crate::osc_debug::stop();
  session_alive.store(false, Ordering::SeqCst);
  running.store(false, Ordering::SeqCst);

  for task in timeout_tasks { task.cancel().await; }
  if let Some(task) = online_task { task.cancel().await; }
  device_test::drain_test_commands().await;
  stop_devices(&devices, running).await;
  giggletech_osc::set_output_enabled(false).await;
  if let Some(query) = query { query.stop().await; }
  drop(rx_socket);
  if let Some(e) = session_error { return Err(e); }
  Ok(should_restart)
}

fn online_monitor_interval_ms(global_config: &config::GlobalConfig) -> u64 {
  let broadcast_secs = global_config.online_status_broadcast_seconds;
  if broadcast_secs > 0 {
    broadcast_secs * 1000
  } else {
    5000
  }
}

fn spawn_online_monitor(
  alive: Arc<AtomicBool>,
  global_config: &config::GlobalConfig,
  devices: &[config::DeviceConfig],
  poll_interval_ms: u64,
) -> Option<task::JoinHandle<()>> {
  let broadcast_secs = global_config.online_status_broadcast_seconds;
  let vrc_targets: Vec<(String, String)> = devices
    .iter()
    .filter_map(|d| {
      d.online_parameter.as_ref().map(|p| {
        (d.device_uri.as_ref().clone(), p.as_ref().clone())
      })
    })
    .collect();

  if vrc_targets.is_empty() {
    return None;
  }

  let monitor = device_ping::monitor();

  Some(task::spawn(async move {
    use std::collections::HashMap;
    let mut last: HashMap<String, bool> = HashMap::new();

    while alive.load(Ordering::SeqCst) {
      for (ip, param) in vrc_targets.iter() {
        let Some(current) = monitor.get(ip) else {
          continue;
        };
        let prev = last.insert(ip.clone(), current);
        let changed = prev != Some(current);

        if !changed && prev.is_some() && broadcast_secs == 0 {
          continue;
        }

        let pulse = changed && current;
        match vrc_osc::send_avatar_parameter(param, current, pulse).await {
          Ok(()) if changed => log_ui::status(&format!("{} {}", param, current)),
          Ok(()) => {},
          Err(e) => log_ui::error(&format!("VRChat online-status send failed for {}: {}", param, e)),
        }
      }

      task::sleep(std::time::Duration::from_millis(poll_interval_ms)).await;
    }
  }))
}

async fn stop_devices(devices: &[config::DeviceConfig], running: Arc<AtomicBool>) {
  running.store(false, Ordering::SeqCst);
  handle_proximity_parameter::DEVICE_LAST_VALUE.lock().await.clear();
  handle_proximity_parameter::DEVICE_VELOCITY_EMA.lock().await.clear();
  osc_timeout::DEVICE_LAST_SIGNAL_TIME.lock().unwrap().clear();
  for device in devices {
    if let Err(e) = crate::stop_pats::stop_device_immediate(&device.device_uri, running.clone()).await { log_ui::error(&format!("Stop failed: {}", e)); }
  }
}

async fn process_osc_packet(
  packet: OscPacket,
  global_config: &config::GlobalConfig,
  devices: &mut [config::DeviceConfig],
  running: Arc<AtomicBool>,
) -> Result<bool> {
  match packet {
    OscPacket::Bundle(_) => {}
    OscPacket::Message(message) => {
      let (address, osc_value) = message.as_tuple();

      if address == "/avatar/change" {
        if let [OscType::String(_avatar_id)] = osc_value {
          device_test::drain_test_commands().await;
          stop_devices(devices, running).await;
          device_test::enable_tests(!global_config.network.diagnostics_only());

        }
        return Ok(true);
      }

      let value = match osc_value {
        [OscType::Float(v)] if v.is_finite() => v.clamp(0.0, 1.0),
        _ => return Ok(true),
      };
      if global_config.network.diagnostics_only() {
        // Keep the existing proximity visualizer live while waiting for sender selection.
        for device in devices.iter().filter(|d| address == *d.proximity_parameter) {
          log_ui::notify_prox_signal(device.device_uri.as_str(), address, value);
        }
        return Ok(true);
      }

      for device in devices.iter_mut() {
        if let Some(ref max_speed_param) = device.max_speed_parameter {
          if address == max_speed_param.as_ref() {
            let new_max = value.clamp(global_config.minimum_max_speed, 1.0);
            device.max_speed = new_max;
            let percent = (new_max * 100.0).round().clamp(1.0, 100.0) as u32;
            log_ui::notify_max_speed_from_vrc(device.device_uri.as_ref(), percent);
            let max_tx = (new_max * 0.66 * device.speed_scale * 255.0).round();
            log_ui::update_device_motor_max_tx(device.device_uri.as_ref(), max_tx);
            continue;
          }
        }
        if address == *device.proximity_parameter {
          handle_proximity_parameter::handle_proximity_parameter(
            running.clone(),
            value,
            device.clone(),
          )
          .await?;
        }
      }
    }
  }
  Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_std::{net::UdpSocket, future::timeout};
    use std::time::Duration;

    fn message(address: &str, value: OscType) -> OscPacket {
        OscPacket::Message(async_osc::OscMessage { addr: address.into(), args: vec![value] })
    }
    async fn motor(socket: &UdpSocket) -> i32 {
        let mut bytes = [0u8; 1024];
        let (n, _) = timeout(Duration::from_secs(1), socket.recv_from(&mut bytes)).await.unwrap().unwrap();
        match rosc::decoder::decode(&bytes[..n]).unwrap() {
            OscPacket::Message(m) => match m.args[0] { OscType::Int(v) => v, _ => panic!("not integer motor") },
            _ => panic!("not motor message"),
        }
    }
    async fn silent(socket: &UdpSocket) {
        let mut bytes = [0u8; 1024];
        assert!(timeout(Duration::from_millis(100), socket.recv_from(&mut bytes)).await.is_err());
    }
    #[async_std::test]
    async fn motor_gate_validation_release_avatar_timeout_and_shutdown() {
        // The sole motor integration test uses a synthetic puck on loopback only.
        let puck = UdpSocket::bind("127.0.0.1:8888").await.unwrap();
        let (mut global, mut devices) = config::test_configuration();
        let running = Arc::new(AtomicBool::new(false));
        let prox = "/avatar/parameters/proximity_01";
        global.network.receive_only = true;
        giggletech_osc::set_output_enabled(false).await;
        giggletech_osc::send_data("127.0.0.1", 100).await.unwrap();
        giggletech_osc::send_data("127.0.0.1", 0).await.unwrap();
        device_test::enable_tests(true); // Even test controls cannot bypass the output guard.
        device_test::set_device_motor("127.0.0.1".into(), 0.8);
        process_osc_packet(message(prox, OscType::Float(0.8)), &global, &mut devices, running.clone()).await.unwrap();
        device_test::drain_test_commands().await;
        silent(&puck).await;
        global.network.receive_only = false;
        giggletech_osc::set_output_enabled(true).await;
        for value in [OscType::Float(f32::NAN), OscType::Float(f32::INFINITY), OscType::String("0.8".into()), OscType::Int(1), OscType::Bool(true)] {
            process_osc_packet(message(prox, value), &global, &mut devices, running.clone()).await.unwrap();
        }
        silent(&puck).await;
        process_osc_packet(message("/avatar/parameters/power", OscType::Float(99.0)), &global, &mut devices, running.clone()).await.unwrap();
        assert_eq!(devices[0].max_speed, 1.0);
        process_osc_packet(message(prox, OscType::Float(0.5)), &global, &mut devices, running.clone()).await.unwrap();
        assert!(motor(&puck).await > 0); assert!(motor(&puck).await > 0);
        process_osc_packet(message(prox, OscType::Float(0.0)), &global, &mut devices, running.clone()).await.unwrap();
        crate::terminator::stop(running.clone()).await.unwrap();
        for _ in 0..10 { assert_eq!(motor(&puck).await, 0); }
        // Drain any zero emitted by the just-cancelled periodic worker.
        let mut bytes = [0u8;1024];
        while timeout(Duration::from_millis(30), puck.recv_from(&mut bytes)).await.is_ok() {}
        process_osc_packet(message("/avatar/change", OscType::String("avtr_test".into())), &global, &mut devices, running.clone()).await.unwrap();
        for _ in 0..10 { assert_eq!(motor(&puck).await, 0); }
        assert!(handle_proximity_parameter::DEVICE_LAST_VALUE.lock().await.is_empty());
        osc_timeout::DEVICE_LAST_SIGNAL_TIME.lock().unwrap().insert("127.0.0.1".into(), std::time::Instant::now() - Duration::from_secs(5));
        let alive = Arc::new(AtomicBool::new(true));
        let flag = alive.clone();
        let worker = task::spawn(async move { osc_timeout::osc_timeout("127.0.0.1", 1, flag).await.unwrap(); });
        // Timeout sleeps one second before checking.
        task::sleep(Duration::from_millis(1100)).await;
        assert_eq!(motor(&puck).await, 0); assert_eq!(motor(&puck).await, 0);
        alive.store(false, Ordering::SeqCst); worker.cancel().await;
        stop_devices(&devices, running).await;
        for _ in 0..10 { assert_eq!(motor(&puck).await, 0); }
        giggletech_osc::set_output_enabled(false).await;
        silent(&puck).await;
        // Exercise actual receive-loop filtering, bundles, malformed datagrams, and reload cleanup.
        for pass in 0..3 {
            crate::osc_debug::set_enabled(pass != 1);
            let reservation = UdpSocket::bind("127.0.0.1:0").await.unwrap();
            let destination = reservation.local_addr().unwrap();
            drop(reservation);
            let (mut cfg, devs) = config::test_configuration();
            cfg.port_rx = Arc::new(destination.port().to_string());
            cfg.network.sender_ip = "127.0.0.1".into();
            let (restart_tx, restart_rx) = channel::bounded(1);
            let client = async {
                task::sleep(Duration::from_millis(60)).await;
                let rejected = UdpSocket::bind("127.0.0.2:0").await.unwrap();
                let bytes = rosc::encoder::encode(&message(prox, OscType::Float(0.8))).unwrap();
                rejected.send_to(&bytes, destination).await.unwrap();
                silent(&puck).await;
                let tx = UdpSocket::bind("127.0.0.1:0").await.unwrap();
                tx.send_to(b"invalid", destination).await.unwrap();
                let unmapped = OscPacket::Message(async_osc::OscMessage {
                    addr: "/phone/test".into(), args: vec![OscType::Bool(true), OscType::String("hello <phone>".into())],
                });
                tx.send_to(&rosc::encoder::encode(&unmapped).unwrap(), destination).await.unwrap();
                let bundle = OscPacket::Bundle(async_osc::OscBundle { timetag: (0,1), content: vec![message(prox, OscType::Float(0.4))] });
                tx.send_to(&rosc::encoder::encode(&bundle).unwrap(), destination).await.unwrap();
                assert!(motor(&puck).await > 0); assert!(motor(&puck).await > 0);
                restart_tx.send(()).await.unwrap();
                for _ in 0..10 { assert_eq!(motor(&puck).await, 0); }
            };
            let (result, ()) = futures::join!(run_configured_session(&restart_rx, cfg, devs), client);
            assert!(result.unwrap());
            let debug = crate::osc_debug::snapshot(0);
            if pass == 1 {
                assert!(debug.entries.is_empty(), "disabled debug capture must stay empty while motors work");
            } else {
                assert!(debug.entries.iter().any(|e| e.status == "Sender blocked"));
                assert!(debug.entries.iter().any(|e| e.status == "Decode error"));
                assert!(debug.entries.iter().any(|e| e.address == "/phone/test"));
                assert!(serde_json::to_string(&debug).unwrap().contains("hello <phone>"));
            }
            crate::osc_debug::set_enabled(false);
            assert!(crate::osc_debug::snapshot(0).entries.is_empty());
            let _rebound = UdpSocket::bind(destination).await.unwrap();
            silent(&puck).await;
        }
    }
}
