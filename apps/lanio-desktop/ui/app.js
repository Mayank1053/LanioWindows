(() => {
  'use strict';

  const invoke = window.__TAURI__?.core?.invoke;
  const dialogOpen = window.__TAURI__?.dialog?.open || window.__TAURI_PLUGIN_DIALOG__?.open;

  const TAB_META = {
    deck: ['Server Deck', 'Manage your Windows media server, firewall rules, and phone remote access'],
    pairing: ['Phone & Stremio Pairing', 'Scan from your phone browser or copy to Stremio over local Wi-Fi'],
    console: ['Screening Room Console', 'Full media library, TMDB rematching, file explorer & live logs'],
    setup: ['Server Setup', 'Choose media folders, port, TMDB API key & LAN access settings'],
  };

  let currentState = null;
  let activeTab = 'deck';
  let loadedConsoleUrl = '';
  let extraFolders = [];

  const $ = (id) => document.getElementById(id);

  function renderExtraFolders() {
    const list = $('extra-folders-list');
    if (!extraFolders.length) {
      list.innerHTML = '<div class="muted" style="font-size:12px">No extra folders added.</div>';
      return;
    }
    list.innerHTML = extraFolders
      .map(
        (folder, idx) => `
        <div class="extra-folder-row">
          <span>${folder.replace(/&/g, '&amp;').replace(/</g, '&lt;')}</span>
          <button type="button" class="btn btn-ghost sm" data-remove-extra="${idx}">✕</button>
        </div>`
      )
      .join('');
  }

  function toast(msg, kind = 'info') {
    const box = $('toast-box');
    const el = document.createElement('div');
    el.className = `toast ${kind}`;
    el.textContent = msg;
    box.appendChild(el);
    setTimeout(() => el.remove(), 3500);
  }

  async function copyText(text, label) {
    try {
      await navigator.clipboard.writeText(text);
      toast(`${label} copied`, 'ok');
    } catch (_) {
      toast(`Could not copy ${label}`, 'err');
    }
  }

  function switchTab(tab) {
    activeTab = tab;
    document.querySelectorAll('.nav-btn').forEach((b) => {
      b.classList.toggle('active', b.dataset.tab === tab);
    });
    document.querySelectorAll('.tab-pane').forEach((p) => {
      p.classList.toggle('active', p.id === `tab-${tab}`);
    });
    const [title, sub] = TAB_META[tab] || ['Lanio', ''];
    $('stage-title').textContent = title;
    $('stage-subtitle').textContent = sub;
    syncConsoleFrame();
  }

  function syncConsoleFrame() {
    if (!currentState) return;
    const isRunning = currentState.server_status?.state === 'running';
    $('console-stopped').classList.toggle('hidden', isRunning);
    $('console-frame').classList.toggle('hidden', !isRunning);
    if (isRunning && activeTab === 'console') {
      if (loadedConsoleUrl !== currentState.local_url) {
        loadedConsoleUrl = currentState.local_url;
        $('console-frame').src = currentState.local_url;
      }
    }
  }

  function applyState(st, populateForm = false) {
    currentState = st;
    const status = st.server_status;
    const isRunning = status.state === 'running';
    const isError = status.state === 'error';

    const pill = $('server-pill');
    pill.className = `status-pill ${isRunning ? 'running' : isError ? 'error' : 'stopped'}`;
    pill.title = isError ? status.message || 'Server error' : '';
    $('server-pill-text').textContent = isRunning
      ? `ONLINE · :${status.port}`
      : isError
      ? 'ERROR'
      : 'STOPPED';

    $('rail-lan-ip').textContent = st.lan_ip || 'localhost';
    $('rail-streams').textContent = String(st.active_streams ?? 0);
    $('rail-firewall').textContent = st.firewall_allowed ? 'OPEN' : 'CHECK';

    $('btn-start-stop').textContent = isRunning ? 'Stop Server' : 'Start Server';
    $('btn-restart').disabled = !isRunning;
    $('btn-rescan').disabled = !isRunning;

    $('wizard-callout').classList.toggle('hidden', st.desktop_prefs.wizard_completed);

    const extraCount = st.config.extra_media_paths?.length || 0;
    $('deck-media-path').textContent =
      st.config.media_path +
      (st.config.media_path_exists ? '' : ' (folder not found)') +
      (extraCount ? ` (+${extraCount} extra)` : '');
    $('deck-phone-url').textContent = st.phone_url;
    $('deck-mdns-url').textContent = st.mdns_url || 'Unavailable';
    $('deck-manifest-url').textContent = st.manifest_url;
    $('deck-config-path').textContent = st.config.config_path;

    const fwChip = $('fw-chip');
    fwChip.textContent = st.firewall_allowed ? 'RULE ACTIVE' : 'NEEDS RULE';
    fwChip.className = `chip ${st.firewall_allowed ? 'ok' : 'warn'}`;

    const sleepBadge = $('sleep-badge');
    sleepBadge.textContent = st.sleep_guard_active ? 'AWAKE (STREAMING)' : 'SLEEP GUARD IDLE';
    sleepBadge.className = `chip ${st.sleep_guard_active ? 'ok' : ''}`;

    $('pref-autostart-server').checked = st.desktop_prefs.auto_start_server;
    $('pref-minimize-tray').checked = st.desktop_prefs.minimize_to_tray;
    $('pref-sleep-guard').checked = st.desktop_prefs.prevent_sleep_while_streaming;
    $('pref-win-startup').checked = st.windows_startup;

    $('qr-phone-box').innerHTML = st.phone_qr_svg;
    $('qr-stremio-box').innerHTML = st.stremio_qr_svg;
    $('qr-phone-url').textContent = st.phone_url;
    $('qr-stremio-url').textContent = st.manifest_url;

    if (populateForm) {
      $('f-media-path').value = st.config.media_path;
      extraFolders = [...(st.config.extra_media_paths || [])];
      renderExtraFolders();
      $('f-port').value = st.config.port;
      $('f-base-url').value = st.config.base_url;
      $('f-public-url').value = st.config.public_url;
      $('f-poster-url').value = st.config.poster_url;
      $('f-scan-cron').value = st.config.scan_cron;
      $('f-unmatched').checked = st.config.unmatched_catalog;
      $('f-tmdb-status').textContent = st.config.has_tmdb_api_key ? '(saved)' : '(unset)';
      $('f-pw-status').textContent = st.config.password_set ? '(set)' : '(none)';
      $('f-cfg-path').textContent = st.config.config_path;
      $('f-tmdb-key').value = '';
      $('f-password').value = '';
      $('f-clear-pw').checked = false;
    }

    if (!isRunning) {
      loadedConsoleUrl = '';
    }
    syncConsoleFrame();
  }

  async function refreshState(populateForm = false) {
    if (!invoke) return;
    const st = await invoke('get_dashboard_state');
    applyState(st, populateForm);
    if (!st.desktop_prefs.wizard_completed && populateForm) {
      switchTab('setup');
    }
  }

  async function savePrefs() {
    try {
      const st = await invoke('update_desktop_prefs', {
        payload: {
          auto_start_server: $('pref-autostart-server').checked,
          minimize_to_tray: $('pref-minimize-tray').checked,
          prevent_sleep_while_streaming: $('pref-sleep-guard').checked,
          windows_startup: $('pref-win-startup').checked,
        },
      });
      applyState(st);
      toast('Windows host preferences updated', 'ok');
    } catch (e) {
      toast(`Preference update failed: ${e}`, 'err');
      refreshState(false);
    }
  }

  function wire() {
    document.querySelectorAll('.nav-btn').forEach((btn) => {
      btn.addEventListener('click', () => switchTab(btn.dataset.tab));
    });

    $('btn-goto-setup').addEventListener('click', () => switchTab('setup'));
    $('btn-show-qr').addEventListener('click', () => switchTab('pairing'));

    $('btn-start-stop').addEventListener('click', async () => {
      const running = currentState?.server_status?.state === 'running';
      try {
        const st = await invoke(running ? 'stop_server' : 'start_server');
        applyState(st);
        toast(running ? 'Server stopped' : 'Server started', 'ok');
      } catch (e) {
        toast(String(e), 'err');
      }
    });

    $('btn-console-start').addEventListener('click', async () => {
      try {
        const st = await invoke('start_server');
        applyState(st);
        toast('Server started', 'ok');
      } catch (e) {
        toast(String(e), 'err');
      }
    });

    $('btn-restart').addEventListener('click', async () => {
      try {
        const st = await invoke('restart_server');
        loadedConsoleUrl = '';
        applyState(st);
        toast('Server restarted', 'ok');
      } catch (e) {
        toast(`Restart failed: ${e}`, 'err');
      }
    });

    $('btn-rescan').addEventListener('click', async () => {
      try {
        await invoke('trigger_rescan');
        toast('Library rescan triggered', 'ok');
      } catch (e) {
        toast(String(e), 'err');
      }
    });

    $('btn-open-phone-browser').addEventListener('click', async () => {
      if (!currentState) return;
      const target =
        currentState.server_status?.state === 'running'
          ? currentState.local_url
          : currentState.phone_url;
      try {
        await invoke('open_in_browser', { url: target });
      } catch (e) {
        toast(String(e), 'err');
      }
    });

    $('btn-copy-phone').addEventListener('click', () =>
      currentState && copyText(currentState.phone_url, 'Phone URL')
    );
    $('btn-qr-copy-phone').addEventListener('click', () =>
      currentState && copyText(currentState.phone_url, 'Phone URL')
    );
    $('btn-copy-manifest').addEventListener('click', () =>
      currentState && copyText(currentState.manifest_url, 'Manifest URL')
    );
    $('btn-qr-copy-stremio').addEventListener('click', () =>
      currentState && copyText(currentState.manifest_url, 'Manifest URL')
    );

    $('btn-allow-firewall').addEventListener('click', async () => {
      if (!currentState) return;
      try {
        const st = await invoke('allow_firewall_port', { port: currentState.config.port });
        applyState(st);
        toast('Windows Firewall rule added', 'ok');
      } catch (e) {
        toast(`Firewall rule failed: ${e}`, 'err');
      }
    });

    ['pref-autostart-server', 'pref-minimize-tray', 'pref-sleep-guard', 'pref-win-startup'].forEach(
      (id) => $(id).addEventListener('change', savePrefs)
    );

    $('btn-browse-folder').addEventListener('click', async () => {
      if (!dialogOpen) {
        toast('Folder picker unavailable; paste path directly', 'err');
        return;
      }
      const selected = await dialogOpen({ directory: true, multiple: false, title: 'Select Media Library Folder' });
      if (selected) {
        $('f-media-path').value = Array.isArray(selected) ? selected[0] : selected;
      }
    });

    $('btn-add-extra-folder').addEventListener('click', async () => {
      if (!dialogOpen) {
        toast('Folder picker unavailable', 'err');
        return;
      }
      const selected = await dialogOpen({ directory: true, multiple: false, title: 'Add Extra Media Folder' });
      if (selected) {
        const folder = Array.isArray(selected) ? selected[0] : selected;
        if (folder && !extraFolders.includes(folder)) {
          extraFolders.push(folder);
          renderExtraFolders();
        }
      }
    });

    $('extra-folders-list').addEventListener('click', (e) => {
      const btn = e.target.closest('[data-remove-extra]');
      if (!btn) return;
      extraFolders.splice(Number(btn.dataset.removeExtra), 1);
      renderExtraFolders();
    });

    $('btn-import-env').addEventListener('click', async () => {
      if (!dialogOpen) return;
      const selected = await dialogOpen({ multiple: false, title: 'Select existing .env file' });
      if (!selected) return;
      try {
        const path = Array.isArray(selected) ? selected[0] : selected;
        const imported = await invoke('import_dotenv_file', { path });
        $('f-media-path').value = imported.media_path || '';
        extraFolders = [...(imported.extra_media_paths || [])];
        renderExtraFolders();
        $('f-port').value = imported.port || 8078;
        $('f-base-url').value = imported.base_url || '';
        $('f-public-url').value = imported.public_url || '';
        $('f-poster-url').value = imported.poster_url || '';
        $('f-scan-cron').value = imported.scan_cron || '';
        $('f-unmatched').checked = Boolean(imported.unmatched_catalog);
        if (imported.tmdb_api_key) $('f-tmdb-key').value = imported.tmdb_api_key;
        toast('Imported values from .env — review and click Save & Apply', 'ok');
      } catch (e) {
        toast(`Import failed: ${e}`, 'err');
      }
    });

    $('setup-form').addEventListener('submit', async (e) => {
      e.preventDefault();
      try {
        const st = await invoke('save_and_apply_config', {
          payload: {
            media_path: $('f-media-path').value.trim(),
            extra_media_paths: extraFolders,
            port: Number($('f-port').value),
            base_url: $('f-base-url').value.trim(),
            public_url: $('f-public-url').value.trim(),
            poster_url: $('f-poster-url').value.trim(),
            scan_cron: $('f-scan-cron').value.trim(),
            tmdb_api_key: $('f-tmdb-key').value.trim() || null,
            password: $('f-password').value.trim() || null,
            clear_password: $('f-clear-pw').checked,
            unmatched_catalog: $('f-unmatched').checked,
            start_now: true,
          },
        });
        loadedConsoleUrl = '';
        applyState(st, true);
        toast('Configuration saved and server started', 'ok');
        switchTab('deck');
      } catch (err) {
        toast(`Save failed: ${err}`, 'err');
      }
    });
  }

  wire();
  refreshState(true);
  setInterval(() => refreshState(false), 4000);
})();
