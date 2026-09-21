// Live debug view, independent of configuration saving and motor control.
let oscDebugEnabled = false;
let oscDebugCursor = 0;
let oscDebugSession = null;
let oscDebugEntries = [];
let oscDebugSnapshot = null;
let oscDebugSkipped = 0;
let oscDebugTimer = null;
let oscDebugPendingAt = 0;

function pollOscDebug() {
  if (!oscDebugEnabled || document.hidden) return;
  if (oscDebugPendingAt && Date.now() - oscDebugPendingAt < 2000) return;
  oscDebugPendingAt = Date.now();
  window.ipc.postMessage('osc-debug:' + oscDebugCursor);
}
function toggleOscDebug(enabled) {
  oscDebugEnabled = enabled;
  document.getElementById('osc-debug-panel').hidden = !enabled;
  clearInterval(oscDebugTimer);
  oscDebugPendingAt = 0;
  oscDebugEntries = [];
  oscDebugCursor = 0;
  oscDebugSkipped = 0;
  window.ipc.postMessage('osc-debug-enabled:' + (enabled ? '1' : '0'));
  if (enabled) {
    renderOscDebug();
    pollOscDebug();
    oscDebugTimer = setInterval(pollOscDebug, 250);
  }
}
window.oscDebugReceive = function(snapshot) {
  oscDebugPendingAt = 0;
  if (!oscDebugEnabled) return;
  if (oscDebugSession !== snapshot.session) {
    oscDebugSession = snapshot.session;
    oscDebugEntries = [];
    oscDebugSkipped = 0;
  }
  oscDebugSnapshot = snapshot;
  oscDebugCursor = snapshot.cursor;
  oscDebugSkipped += snapshot.skipped;
  oscDebugEntries = oscDebugEntries.concat(snapshot.entries).slice(-256);
  renderOscDebug();
};
function oscDebugVisibleEntries() {
  const filter = document.getElementById('osc-debug-filter').value.trim().toLowerCase();
  return oscDebugEntries.filter(e => !filter || (e.address + ' ' + e.sender).toLowerCase().includes(filter));
}
function oscDebugValues(entry) {
  if (!entry.arguments.length) return entry.status === 'Decode error' ? '' : '(no arguments)';
  let text = entry.arguments.map(a => a.kind + ': ' + a.value).join(' | ');
  if (entry.argument_count > entry.arguments.length) text += ' | ... (' + entry.argument_count + ' arguments)';
  return text;
}
function renderOscDebug() {
  const s = oscDebugSnapshot;
  document.getElementById('osc-debug-receiver').textContent = s && s.receiver
    ? 'Send OSC to ' + s.receiver + ' (UDP)' : 'Receiver has not started. Check Console for errors.';
  document.getElementById('osc-debug-summary').textContent = s
    ? (s.active ? 'Listening' : 'Stopped') + ' | ' + s.received + ' received | ' + s.invalid + ' decode errors' +
      (oscDebugSkipped ? ' | ' + oscDebugSkipped + ' older messages skipped' : '')
    : 'Connecting to receiver...';
  const list = document.getElementById('osc-debug-lines');
  const scrollTop = list.scrollTop;
  const entries = oscDebugVisibleEntries().slice().reverse();
  const fragment = document.createDocumentFragment();
  if (!entries.length) {
    const empty = document.createElement('p');
    empty.className = 'osc-debug-empty';
    empty.textContent = oscDebugEntries.length ? 'No messages match this filter.' :
      'Waiting for OSC messages. Set your phone app to the UDP address above, or enable OSC in VRChat on Quest. Move a control to send a value.';
    fragment.appendChild(empty);
  }
  for (const entry of entries) {
    const row = document.createElement('div');
    row.className = 'osc-debug-entry' + (entry.status === 'Sender blocked' ? ' osc-debug-blocked' : entry.status === 'Decode error' ? ' osc-debug-error' : '');
    const meta = document.createElement('div');
    meta.className = 'osc-debug-meta';
    meta.textContent = entry.time + ' | ' + (entry.sender || 'Unknown sender') + ' | ' + entry.status;
    const address = document.createElement('div');
    address.className = 'osc-debug-address';
    address.textContent = entry.address;
    const values = document.createElement('div');
    values.className = 'osc-debug-values';
    values.textContent = oscDebugValues(entry);
    row.append(meta, address, values);
    fragment.appendChild(row);
  }
  list.replaceChildren(fragment);
  list.scrollTop = scrollTop;
}
async function copyOscDebug(button) {
  const s = oscDebugSnapshot;
  const lines = oscDebugVisibleEntries().map(e => e.time + ' ' + e.sender + ' [' + e.status + '] ' + e.address + ' ' + oscDebugValues(e));
  const text = 'GiggleTech OSC stream\n' + (s ? 'Receiver: ' + s.receiver + '\nSender filter: ' + (s.sender_filter || 'none') + '\nReceived: ' + s.received + '; decode errors: ' + s.invalid + '\n' : '') + lines.join('\n');
  let copied = false;
  try { await navigator.clipboard.writeText(text); copied = true; } catch (_) {
    const field = document.createElement('textarea');
    field.value = text; field.style.position = 'fixed'; field.style.opacity = '0';
    document.body.appendChild(field); field.select();
    copied = document.execCommand('copy'); field.remove();
  }
  button.textContent = copied ? 'Copied' : 'Select text to copy';
  setTimeout(() => { button.textContent = 'Copy'; }, 2000);
}
window.addEventListener('pagehide', () => {
  clearInterval(oscDebugTimer);
  window.ipc.postMessage('osc-debug-enabled:0');
});
window.ipc.postMessage('osc-debug-enabled:0');
