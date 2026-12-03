const memoryList = document.querySelector('#memoryList');
const toast = document.querySelector('#toast');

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

  const savedToken = localStorage.getItem('pam_api_token');
  let response = await requestWithToken(savedToken);
  if (response.status !== 401) return response;

  for (let attempt = 0; attempt < 3; attempt += 1) {
    const token = prompt('PAM API token');
    if (!token) return response;
    try {
      const candidateResponse = await requestWithToken(token.trim());
      if (candidateResponse.status !== 401) {
        localStorage.setItem('pam_api_token', token.trim());
        return candidateResponse;
      }
      response = candidateResponse;
    } catch (_) {
      response = new Response(JSON.stringify({ error: 'invalid API token' }), { status: 401 });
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
    document.querySelector('#statMemories').textContent = stats.memories;
    document.querySelector('#statTerms').textContent = stats.indexed_terms;
    document.querySelector('#statEvents').textContent = stats.events;
    document.querySelector('#statCompression').textContent = `${Math.round(stats.compression_ratio * 100)}%`;
    document.querySelector('#statCompression').title = `${compactBytes(stats.compressed_bytes)} komprimiert von ${compactBytes(stats.logical_bytes)} logisch`;
  } catch (error) {
    showToast(error.message, true);
  }
}

async function checkHealth() {
  const health = document.querySelector('#health');
  try {
    await api('/api/v1/health');
    health.className = 'status-pill online';
    health.innerHTML = '<span></span>Online';
  } catch (_) {
    health.className = 'status-pill offline';
    health.innerHTML = '<span></span>Offline';
  }
}

function memoryCard(result) {
  const memory = result.memory || result;
  const score = typeof result.score === 'number' ? `<span class="score">${Math.round(result.score * 100)}%</span>` : '';
  const preview = memory.content.length > 700 ? `${memory.content.slice(0, 700)}…` : memory.content;
  const tags = memory.tags.map(tag => `<span class="chip">#${escapeHtml(tag)}</span>`).join('');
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
        <span class="chip">${new Date(memory.updated_at).toLocaleString('de-DE')}</span>
      </div>
      <div class="card-actions">
        <button data-action="useful">Nützlich</button>
        <button data-action="not-useful">Nicht nützlich</button>
        <button data-action="archive">Archivieren</button>
      </div>
    </article>`;
}

async function search(query) {
  memoryList.innerHTML = '<div class="empty">Suche läuft…</div>';
  try {
    const results = await api('/api/v1/search', {
      method: 'POST',
      body: JSON.stringify({ query, limit: 30 }),
    });
    if (!results.length) {
      memoryList.innerHTML = '<div class="empty">Keine passenden Erinnerungen gefunden.</div>';
      return;
    }
    memoryList.innerHTML = results.map(memoryCard).join('');
  } catch (error) {
    memoryList.innerHTML = `<div class="empty">${escapeHtml(error.message)}</div>`;
  }
}

async function loadRecent() {
  try {
    const memories = await api('/api/v1/memories?limit=12');
    memoryList.innerHTML = memories.length
      ? memories.map(memory => memoryCard(memory)).join('')
      : '<div class="empty">Noch keine Erinnerungen gespeichert.</div>';
  } catch (error) {
    memoryList.innerHTML = `<div class="empty">${escapeHtml(error.message)}</div>`;
  }
}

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
    showToast(result.duplicate ? 'Doppelte Erinnerung erkannt und verknüpft.' : 'Erinnerung gespeichert.');
    formElement.reset();
    formElement.elements.agent.value = 'manual';
    await Promise.all([loadStats(), loadRecent()]);
  } catch (error) {
    showToast(error.message, true);
  }
});

document.querySelector('#searchForm').addEventListener('submit', event => {
  event.preventDefault();
  search(document.querySelector('#searchInput').value);
});

document.querySelector('#optimizeBtn').addEventListener('click', async () => {
  try {
    const report = await api('/api/v1/optimize', { method: 'POST', body: '{}' });
    showToast(`Index optimiert: ${report.rebuilt_terms} Terme in ${report.duration_ms} ms.`);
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
      showToast('Erinnerung archiviert; Verlauf bleibt erhalten.');
    } else {
      await api(`/api/v1/memories/${id}/feedback`, {
        method: 'POST',
        body: JSON.stringify({ helpful: button.dataset.action === 'useful' }),
      });
      showToast('Feedback gespeichert; Ranking wurde angepasst.');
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

checkHealth();
loadStats();
loadRecent();
setInterval(checkHealth, 10000);
