//! Owned stop workers; cancel and await before starting new motor work.
use async_osc::Result;
use async_std::{sync::{Arc, Mutex}, task};
use once_cell::sync::Lazy;
use std::{collections::HashMap, sync::atomic::{AtomicBool, Ordering}, time::Duration};
use crate::giggletech_osc;

static WORKERS: Lazy<Mutex<HashMap<usize, task::JoinHandle<()>>>> = Lazy::new(|| Mutex::new(HashMap::new()));

pub(crate) async fn start(running: Arc<AtomicBool>, device_ip: &Arc<String>) -> Result<()> {
    stop(running.clone()).await?;
    let key = Arc::as_ptr(&running) as usize;
    let ip = device_ip.clone();
    let mut workers = WORKERS.lock().await;
    running.store(true, Ordering::SeqCst);
    workers.insert(key, task::spawn(async move {
        while running.load(Ordering::SeqCst) {
            if let Err(e) = giggletech_osc::send_data(&ip, 0).await {
                crate::log_ui::error(&format!("Stop worker failed for {}: {}", ip, e));
                break;
            }
            task::sleep(Duration::from_secs(1)).await;
        }
    }));
    Ok(())
}
pub(crate) async fn stop(running: Arc<AtomicBool>) -> Result<()> {
    running.store(false, Ordering::SeqCst);
    let key = Arc::as_ptr(&running) as usize;
    let mut workers = WORKERS.lock().await;
    if let Some(worker) = workers.remove(&key) { worker.cancel().await; }
    Ok(())
}
