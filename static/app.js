const memoryList = document.querySelector('#memoryList');
const contextOutput = document.querySelector('#contextOutput');
const copyContextBtn = document.querySelector('#copyContextBtn');
const toast = document.querySelector('#toast');


function storageGet(key) {
  try {
    return window.localStorage.getItem(key);
  } catch (_) {
    return null;
  }
}

function storageSet(key, value) {
  try {
    window.localStorage.setItem(key, value);
  } catch (_) {}
}

const translations = {
  en: {
    brandSubtitle: 'Persistent Agent Memory', navCapture: 'Capture', navMemories: 'Memories', statusLabel: 'Status', statsLabel: 'Memory bank',
    statMemories: 'Memories', statTerms: 'Index terms', statCompression: 'Space saved', statEvents: 'Audit events', languageLabel: 'Language', themeLabel: 'Theme', light: 'Light', dark: 'Dark',
    overline: 'Local-first memory infrastructure', pageTitle: 'Memory', pageSubtitle: 'Capture, retrieve and refine knowledge across every coding agent.',
    optimize: 'Optimize', export: 'Export', captureTitle: 'Capture memory', captureSubtitle: 'Deduplicated, compressed and indexed immediately.',
    title: 'Title', content: 'Content', agent: 'Agent', project: 'Project', kind: 'Kind', tags: 'Tags', save: 'Save memory',
    searchTitle: 'Search and retrieve', searchSubtitle: 'Ranking combines matches, importance, recency and feedback.', search: 'Search',
    titlePlaceholder: 'What should the agent know?', contentPlaceholder: 'Facts, decisions, preferences, debugging knowledge …', optional: 'optional', searchPlaceholder: 'Search memories…',
    emptyInitial: 'No search yet.', connecting: 'Connecting…', online: 'Online', offline: 'Offline', searching: 'Searching…', noResults: 'No matching memories found.', noMemories: 'No memories saved yet.',
    useful: 'Useful', notUseful: 'Not useful', archive: 'Archive', memorySaved: 'Memory saved.', duplicateLinked: 'Duplicate memory detected and linked.',
    memoryArchived: 'Memory archived; history remains available.', feedbackSaved: 'Feedback saved; ranking was updated.', invalidApiToken: 'invalid API token',
    contextLabel: 'Agent context loop', contextHint: 'Build a compact memory pack for the current task and hand it back to any agent.', buildContext: 'Build context', copyContext: 'Copy',
    buildingContext: 'Building context…', noContext: 'No matching memories are available for this context yet.', contextCopied: 'Context copied.', contextCopyFailed: 'Context could not be copied.',
    contextPackTitle: 'Memory context', allMemories: 'current memories', contextGenerated: 'generated'
  },
  de: {
    brandSubtitle: 'Persistentes Agenten-Gedächtnis', navCapture: 'Speichern', navMemories: 'Erinnerungen', statusLabel: 'Status', statsLabel: 'Gedächtnis',
    statMemories: 'Erinnerungen', statTerms: 'Indexterme', statCompression: 'Ersparnis', statEvents: 'Audit-Events', languageLabel: 'Sprache', themeLabel: 'Modus', light: 'Hell', dark: 'Dunkel',
    overline: 'Lokale Memory-Infrastruktur', pageTitle: 'Memory', pageSubtitle: 'Wissen über alle Coding-Agenten hinweg speichern, abrufen und verbessern.',
    optimize: 'Optimieren', export: 'Export', captureTitle: 'Erinnerung speichern', captureSubtitle: 'Sofort dedupliziert, komprimiert und indexiert.',
    title: 'Titel', content: 'Inhalt', agent: 'Agent', project: 'Projekt', kind: 'Art', tags: 'Tags', save: 'Speichern',
    searchTitle: 'Suchen und abrufen', searchSubtitle: 'Ranking kombiniert Treffer, Wichtigkeit, Aktualität und Feedback.', search: 'Suchen',
    titlePlaceholder: 'Was soll der Agent wissen?', contentPlaceholder: 'Fakten, Entscheidungen, Präferenzen, Debugging-Wissen …', optional: 'optional', searchPlaceholder: 'Erinnerungen durchsuchen …',
    emptyInitial: 'Noch keine Suche ausgeführt.', connecting: 'Verbinde…', online: 'Online', offline: 'Offline', searching: 'Suche läuft…', noResults: 'Keine passenden Erinnerungen gefunden.', noMemories: 'Noch keine Erinnerungen gespeichert.',
    useful: 'Nützlich', notUseful: 'Nicht nützlich', archive: 'Archivieren', memorySaved: 'Erinnerung gespeichert.', duplicateLinked: 'Doppelte Erinnerung erkannt und verknüpft.',
    memoryArchived: 'Erinnerung archiviert; Verlauf bleibt erhalten.', feedbackSaved: 'Feedback gespeichert; Ranking wurde angepasst.', invalidApiToken: 'invalid API token',
    contextLabel: 'Agenten-Kontextloop', contextHint: 'Baue ein kompaktes Memory-Pack für die aktuelle Aufgabe und gib es an jeden Agenten weiter.', buildContext: 'Kontext bauen', copyContext: 'Kopieren',
    buildingContext: 'Kontext wird gebaut…', noContext: 'Für diesen Kontext sind noch keine passenden Erinnerungen verfügbar.', contextCopied: 'Kontext kopiert.', contextCopyFailed: 'Kontext konnte nicht kopiert werden.',
    contextPackTitle: 'Memory-Kontext', allMemories: 'aktuelle Erinnerungen', contextGenerated: 'erstellt'
  }
};

let language = storageGet('pam_language') || 'en';
if (!translations[language]) language = 'en';
let theme = storageGet('pam_theme');
if (!['light', 'dark'].includes(theme)) {
  theme = window.matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light';
}
let lastQuery = null;
let memoryItems = null;
let memoryViewMode = 'recent';
let latestStats = null;
let latestContextPack = null;
let latestContextText = '';

function t(key) {
  return translations[language][key] || translations.en[key] || key;
}

function optimizeMessage(report) {
  return language === 'de'
    ? `Index optimiert: ${report.rebuilt_terms} Terme in ${report.duration_ms} ms.`
    : `Index optimized: ${report.rebuilt_terms} terms in ${report.duration_ms} ms.`;
}

function compressionTitle(stats) {
  const compressed = compactBytes(stats.compressed_bytes);
  const logical = compactBytes(stats.logical_bytes);
  return language === 'de'
    ? `${compressed} gespeichert statt ${logical} unkomprimiert`
    : `${compressed} stored instead of ${logical} uncompressed`;
}

function showToast(message, error = false) {
  toast.textContent = message;
  toast.classList.toggle('error', error);
  toast.classList.add('visible');
  clearTimeout(showToast.timer);
  showToast.timer = setTimeout(() => toast.classList.remove('visible'), 3400);
}

async function authorizedFetch(path, options = {}) {
  const requestWithToken = token => fetch(path, {
    ...options,
    headers: {
      'content-type': 'application/json',
      ...(token ? { authorization: `Bearer ${token}` } : {}),
      ...(options.headers || {})
    },
  });

  const savedToken = storageGet('pam_api_token');
  let response = await requestWithToken(savedToken);
  if (response.status !== 401) return response;

  for (let attempt = 0; attempt < 3; attempt += 1) {
    const token = prompt('PAM API token');
    if (!token) return response;
    try {
      const candidateResponse = await requestWithToken(token.trim());
      if (candidateResponse.status !== 401) {
        storageSet('pam_api_token', token.trim());
        return candidateResponse;
      }
      response = candidateResponse;
    } catch (_) {
      response = new Response(JSON.stringify({ error: t('invalidApiToken') }), { status: 401 });
    }
  }
  return response;
}

async function api(path, options = {}) {
  const response = await authorizedFetch(path, options);
  if (!response.ok) {
    let message = `${response.status} ${response.statusText}`;
    try {
      const body = await response.json();
      message = body.error || message;
    } catch (_) {}
    throw new Error(message);
  }
  return response.json();
}

function compactBytes(bytes) {
  if (!bytes) return '0 B';
  const units = ['B', 'KB', 'MB', 'GB'];
  let value = bytes;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return `${value.toFixed(value >= 10 || unit === 0 ? 0 : 1)} ${units[unit]}`;
}

function escapeHtml(value) {
  return String(value).replace(/[&<>"]/g, character => ({
    '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;'
  }[character]));
}

async function loadStats() {
  try {
    const stats = await api('/api/v1/stats');
    latestStats = stats;
    document.querySelector('#statMemories').textContent = stats.memories;
    document.querySelector('#statTerms').textContent = stats.indexed_terms;
    document.querySelector('#statEvents').textContent = stats.events;
    const savings = Math.max(0, Math.min(1, 1 - stats.compression_ratio));
    document.querySelector('#statCompression').textContent = `${Math.round(savings * 100)}%`;
    document.querySelector('#statCompression').title = compressionTitle(stats);
  } catch (error) {
    showToast(error.message, true);
  }
}

async function checkHealth() {
  const health = document.querySelector('#health');
  try {
    await api('/api/v1/health');
    health.className = 'status-pill online';
    health.innerHTML = `<span></span>${t('online')}`;
  } catch (_) {
    health.className = 'status-pill offline';
    health.innerHTML = `<span></span>${t('offline')}`;
  }
}

function memoryCard(result) {
  const memory = result.memory || result;
  const score = typeof result.score === 'number' ? `<span class="score">${Math.round(result.score * 100)}%</span>` : '';
  const preview = memory.content.length > 700 ? `${memory.content.slice(0, 700)}…` : memory.content;
  const tags = memory.tags.map(tag => `<span class="chip">#${escapeHtml(tag)}</span>`).join('');
  const locale = language === 'de' ? 'de-DE' : 'en-US';
  return `
    <article class="memory-card" data-id="${escapeHtml(memory.id)}">
      <div class="memory-top">
        <div class="memory-title">${escapeHtml(memory.title)}</div>
        ${score}
      </div>
      <div class="memory-content">${escapeHtml(preview)}</div>
      <div class="meta">
        <span class="chip">${escapeHtml(memory.kind)}</span>
        <span class="chip">${escapeHtml(memory.agent)}</span>
        ${memory.project ? `<span class="chip">${escapeHtml(memory.project)}</span>` : ''}
        ${tags}
        <span class="chip">${new Date(memory.updated_at).toLocaleString(locale)}</span>
      </div>
      <div class="card-actions">
        <button data-action="useful">${t('useful')}</button>
        <button data-action="not-useful">${t('notUseful')}</button>
        <button data-action="archive">${t('archive')}</button>
      </div>
    </article>`;
}

function renderMemoryItems() {
  if (!memoryItems) return false;
  const emptyKey = memoryViewMode === 'search' ? 'noResults' : 'noMemories';
  memoryList.innerHTML = memoryItems.length
    ? memoryItems.map(memoryCard).join('')
    : `<div class="empty">${t(emptyKey)}</div>`;
  return true;
}

async function search(query) {
  lastQuery = query;
  memoryViewMode = 'search';
  memoryList.innerHTML = `<div class="empty">${t('searching')}</div>`;
  try {
    memoryItems = await api('/api/v1/search', {
      method: 'POST',
      body: JSON.stringify({ query, limit: 30 }),
    });
    renderMemoryItems();
  } catch (error) {
    memoryList.innerHTML = `<div class="empty">${escapeHtml(error.message)}</div>`;
  }
}

async function loadRecent() {
  try {
    memoryViewMode = 'recent';
    memoryItems = await api('/api/v1/memories?limit=12');
    renderMemoryItems();
  } catch (error) {
    memoryList.innerHTML = `<div class="empty">${escapeHtml(error.message)}</div>`;
  }
}

function refreshMemoryView() {
  if (!renderMemoryItems()) {
    loadRecent();
  }
}

function formatContextPack(pack) {
  const locale = language === 'de' ? 'de-DE' : 'en-US';
  const lines = [
    `# ${t('contextPackTitle')}: ${pack.query || t('allMemories')}`,
    `${t('contextGenerated')}: ${new Date(pack.generated_at).toLocaleString(locale)}`,
    '',
  ];
  pack.items.forEach((item, index) => {
    const project = item.project ? ` · ${item.project}` : '';
    lines.push(
      `## ${index + 1}. ${item.title}`,
      `${item.kind} · ${item.agent}${project} · ${Math.round(item.score * 100)}%`,
      '',
      item.content,
      '',
    );
  });
  return lines.join('\n').trimEnd();
}

function renderContextPack() {
  if (!latestContextPack) return;
  if (!latestContextPack.items.length) {
    latestContextText = '';
    contextOutput.textContent = t('noContext');
    copyContextBtn.hidden = true;
    return;
  }
  latestContextText = formatContextPack(latestContextPack);
  contextOutput.textContent = latestContextText;
  copyContextBtn.hidden = false;
}

async function buildContext() {
  const query = document.querySelector('#searchInput').value.trim() || lastQuery || '';
  contextOutput.hidden = false;
  contextOutput.textContent = t('buildingContext');
  copyContextBtn.hidden = true;
  try {
    latestContextPack = await api('/api/v1/context', {
      method: 'POST',
      body: JSON.stringify({ query, max_items: 8, max_chars: 5000 }),
    });
    renderContextPack();
  } catch (error) {
    latestContextPack = null;
    latestContextText = '';
    contextOutput.textContent = error.message;
  }
}

async function copyText(text) {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch (_) {
    const helper = document.createElement('textarea');
    helper.value = text;
    helper.setAttribute('readonly', '');
    helper.style.position = 'fixed';
    helper.style.opacity = '0';
    document.body.appendChild(helper);
    helper.select();
    let copied = false;
    try {
      copied = document.execCommand('copy');
    } catch (_) {}
    helper.remove();
    return copied;
  }
}

function applyTheme() {
  document.documentElement.dataset.theme = theme;
  document.querySelectorAll('.theme-switch button').forEach(button => {
    button.classList.toggle('active', button.dataset.themeChoice === theme);
  });
}

function applyLanguage() {
  document.documentElement.lang = language;
  document.querySelectorAll('[data-i18n]').forEach(element => {
    element.textContent = t(element.dataset.i18n);
  });
  document.querySelectorAll('[data-i18n-placeholder]').forEach(element => {
    element.placeholder = t(element.dataset.i18nPlaceholder);
  });
  document.querySelectorAll('.language-switch button').forEach(button => {
    button.classList.toggle('active', button.dataset.lang === language);
  });
  if (latestStats) {
    document.querySelector('#statCompression').title = compressionTitle(latestStats);
  }
  checkHealth();
  refreshMemoryView();
  renderContextPack();
}

document.querySelectorAll('.language-switch button').forEach(button => {
  button.addEventListener('click', () => {
    if (button.dataset.lang === language) return;
    language = button.dataset.lang;
    storageSet('pam_language', language);
    applyLanguage();
  });
});

document.querySelectorAll('.theme-switch button').forEach(button => {
  button.addEventListener('click', () => {
    theme = button.dataset.themeChoice;
    storageSet('pam_theme', theme);
    applyTheme();
  });
});

document.querySelector('#captureForm').addEventListener('submit', async event => {
  event.preventDefault();
  const formElement = event.currentTarget;
  const form = new FormData(formElement);
  const payload = {
    title: form.get('title'),
    content: form.get('content'),
    agent: form.get('agent'),
    project: form.get('project') || null,
    kind: form.get('kind'),
    tags: String(form.get('tags') || '').split(',').map(tag => tag.trim()).filter(Boolean),
    importance: 0.6,
    confidence: 0.8,
    source: 'web-ui',
  };
  try {
    const result = await api('/api/v1/memories', { method: 'POST', body: JSON.stringify(payload) });
    showToast(result.duplicate ? t('duplicateLinked') : t('memorySaved'));
    formElement.reset();
    formElement.elements.agent.value = 'manual';
    lastQuery = null;
    await Promise.all([loadStats(), loadRecent()]);
  } catch (error) {
    showToast(error.message, true);
  }
});

document.querySelector('#searchForm').addEventListener('submit', event => {
  event.preventDefault();
  search(document.querySelector('#searchInput').value);
});

document.querySelector('#contextBtn').addEventListener('click', buildContext);

copyContextBtn.addEventListener('click', async () => {
  if (!latestContextText) return;
  const copied = await copyText(latestContextText);
  showToast(copied ? t('contextCopied') : t('contextCopyFailed'), !copied);
});

document.querySelector('#optimizeBtn').addEventListener('click', async () => {
  try {
    const report = await api('/api/v1/optimize', { method: 'POST', body: '{}' });
    showToast(optimizeMessage(report));
    loadStats();
  } catch (error) {
    showToast(error.message, true);
  }
});

memoryList.addEventListener('click', async event => {
  const button = event.target.closest('button[data-action]');
  if (!button) return;
  const card = button.closest('.memory-card');
  const id = card.dataset.id;
  try {
    if (button.dataset.action === 'archive') {
      await api(`/api/v1/memories/${id}`, { method: 'DELETE' });
      card.remove();
      if (memoryItems) memoryItems = memoryItems.filter(item => (item.memory || item).id !== id);
      showToast(t('memoryArchived'));
    } else {
      await api(`/api/v1/memories/${id}/feedback`, {
        method: 'POST',
        body: JSON.stringify({ helpful: button.dataset.action === 'useful' }),
      });
      showToast(t('feedbackSaved'));
    }
    loadStats();
  } catch (error) {
    showToast(error.message, true);
  }
});

document.querySelector('#exportLink').addEventListener('click', async event => {
  event.preventDefault();
  try {
    const response = await authorizedFetch('/api/v1/export');
    if (!response.ok) throw new Error(`${response.status} ${response.statusText}`);
    const blob = await response.blob();
    const url = URL.createObjectURL(blob);
    const link = document.createElement('a');
    link.href = url;
    link.download = 'pam-export.jsonl';
    link.click();
    URL.revokeObjectURL(url);
  } catch (error) {
    showToast(error.message, true);
  }
});

applyTheme();
applyLanguage();
loadStats();
setInterval(checkHealth, 10000);
