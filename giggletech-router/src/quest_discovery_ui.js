// The native worker searches for six seconds without blocking the window.
(function () {
  let pending = null;
  let timer = null;
  let choices = [];
  const el = id => document.getElementById(id);
  const status = message => { el('quest-search-status').textContent = message; };
  function finish() {
    clearTimeout(timer);
    el('quest-search-button').disabled = false;
    el('quest-search-button').textContent = 'Find Quest';
  }
  window.findQuest = function () {
    if (pending) return;
    choices = [];
    el('quest-search-choices').hidden = true;
    if (!window.ipc) { status('Search is available in the GiggleTech app.'); return; }
    pending = {
      id: Date.now().toString() + '-' + Math.random().toString(36).slice(2),
      bind_ip: el('net-bind').value.trim(),
      sender: el('net-sender').value.trim(),
      edited: false
    };
    el('quest-search-button').disabled = true;
    el('quest-search-button').textContent = 'Searching...';
    status('Looking for VRChat on your Wi-Fi. Keep VRChat open on your Quest with OSC enabled.');
    timer = setTimeout(() => {
      pending = null;
      finish();
      status('Search timed out. Try again, or enter the Quest IP manually.');
    }, 12000);
    window.ipc.postMessage('quest-search:' + JSON.stringify({ id: pending.id, bind_ip: pending.bind_ip }));
  };
  window.chooseQuest = function (ip) {
    if (!choices.some(candidate => candidate.ip === ip)) return;
    el('net-sender').value = ip;
    updateQuestSettingsUi();
    status('Selected ' + ip + '. Save to apply.');
  };
  window.onQuestSearchResult = function (result) {
    if (!pending || !result || result.id !== pending.id) return;
    const original = pending;
    pending = null;
    finish();
    if (!el('net-lan').checked || original.bind_ip !== el('net-bind').value.trim()) {
      status('Connection settings changed during the search. Click Find Quest again.');
      return;
    }
    if (result.error) { status(result.error); return; }
    choices = Array.isArray(result.candidates) ? result.candidates : [];
    if (!choices.length) {
      status('No VRChat device found. Open VRChat on your Quest, enable OSC, and use the same Wi-Fi. Check the firewall or enter the IP manually.');
      return;
    }
    if (choices.length === 1 && !original.edited && original.sender === el('net-sender').value.trim()) {
      window.chooseQuest(choices[0].ip);
      status('Found VRChat at ' + choices[0].ip + '. Save to use this IP.');
      return;
    }
    const select = el('quest-search-choices');
    select.replaceChildren();
    const placeholder = document.createElement('option');
    placeholder.value = '';
    placeholder.textContent = 'Choose your Quest...';
    select.appendChild(placeholder);
    choices.forEach(candidate => {
      const option = document.createElement('option');
      option.value = candidate.ip;
      option.textContent = candidate.ip + ' — ' + candidate.name;
      select.appendChild(option);
    });
    select.hidden = false;
    status(choices.length > 1 ? 'Several VRChat devices found. Choose your Quest, then Save.' : 'Found VRChat. Your edited IP was kept; choose the result below to replace it.');
  };
  // Keep a user's edits even if they type the original value again during a search.
  ['net-sender', 'net-bind', 'net-lan'].forEach(id => {
    el(id).addEventListener('input', () => { if (pending) pending.edited = true; });
  });
})();
