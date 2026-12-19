const $ = (sel, root = document) => root.querySelector(sel);
const $$ = (sel, root = document) => [...root.querySelectorAll(sel)];
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const esc = (s) =>
  String(s ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));

const PRESETS = {
  deepseek: { baseUrl: 'https://api.deepseek.com/v1', model: 'deepseek-chat' },
  openai: { baseUrl: 'https://api.openai.com/v1', model: 'gpt-4o-mini' },
  qwen: { baseUrl: 'https://dashscope.aliyuncs.com/compatible-mode/v1', model: 'qwen-plus' },
  moonshot: { baseUrl: 'https://api.moonshot.cn/v1', model: 'moonshot-v1-8k' },
  siliconflow: { baseUrl: 'https://api.siliconflow.cn/v1', model: 'deepseek-ai/DeepSeek-V3' },
  ollama: { baseUrl: 'http://127.0.0.1:11434/v1', model: 'qwen2.5:7b' },
  custom: null,
};

let S = null;
const ui = {
  tab: 'new',
  polling: false,
  settingsDirty: false,
  modalWanted: false,
  lastForce: false,
  openExpect: new Set(),
  openRemoved: new Set(),
  expectDrafts: new Map(),
  toastTimer: null,
};

async function api(path, body) {
  const opt = body === undefined ? {} : { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) };
  const res = await fetch(path, opt);
  let data = null;
  try {
    data = await res.json();
  } catch {}
  if (!res.ok) throw new Error((data && data.error) || `请求失败（${res.status}）`);
  return data;
}

function toast(msg, isErr = false) {
  const el = $('#toast');
  el.textContent = msg;
  el.className = 'toast' + (isErr ? ' err' : '');
  el.hidden = false;
  clearTimeout(ui.toastTimer);
  ui.toastTimer = setTimeout(() => {
    el.hidden = true;
  }, isErr ? 5200 : 2600);
}

function fmtPlaytime(min) {
  const m = Number(min) || 0;
  if (m < 60) return `${m} 分钟`;
  const h = m / 60;
  return h >= 100 ? `${Math.round(h)} 小时` : `${h.toFixed(1)} 小时`;
}
function fmtTime(iso) {
  if (!iso) return '—';
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return String(iso);
  return d.toLocaleString('zh-CN', { month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit' });
}
function confLabel(c) {
  return c === 'high' ? '把握大' : c === 'medium' ? '把握中等' : '把握低';
}

/* ---------------- Steam 状态 ---------------- */
function setPill(running) {
  const p = $('#steamPill');
  p.className = 'pill ' + (running ? 'pill-run' : 'pill-ok');
  p.textContent = running ? 'Steam 正在运行 · 扫描前请退出' : 'Steam 未运行 · 可以扫描';
}

async function refreshSteamPill() {
  try {
    const r = await fetch('/api/steam-status').then((x) => x.json());
    setPill(r.running);
    if (ui.modalWanted) handleModalSteam(r.running);
  } catch {
    const p = $('#steamPill');
    p.className = 'pill pill-idle';
    p.textContent = '本地服务未响应';
  }
}

function openSteamModal() {
  ui.modalWanted = true;
  $('#steamModal').hidden = false;
  $('#modalDot').className = 'dot dot-busy';
  $('#modalStatusText').textContent = '正在检测 Steam 状态…';
  refreshSteamPill();
}

async function handleModalSteam(running) {
  if (!ui.modalWanted) return;
  if (running) {
    $('#modalDot').className = 'dot dot-busy';
    $('#modalStatusText').textContent = 'Steam 还在运行，请从托盘彻底退出…';
    return;
  }
  $('#modalDot').className = 'dot dot-ok';
  $('#modalStatusText').textContent = 'Steam 已退出，继续扫描…';
  ui.modalWanted = false;
  $('#steamModal').hidden = true;
  await doScan(ui.lastForce);
}

function closeSteamModal() {
  ui.modalWanted = false;
  $('#steamModal').hidden = true;
}

/* ---------------- 扫描 ---------------- */
function setScanUI(show, text, pct) {
  const bar = $('#scanBar');
  if (!show) {
    bar.hidden = true;
    return;
  }
  bar.hidden = false;
  if (text != null) $('#scanText').textContent = text;
  const p = Math.max(0, Math.min(100, Math.round(pct || 0)));
  $('#scanPct').textContent = p + '%';
  $('#scanFill').style.width = p + '%';
}

async function doScan(force = false) {
  if (ui.polling) return;
  ui.lastForce = !!force;
  const btn = $('#btnScan');
  btn.disabled = true;
  setScanUI(true, '启动扫描…', 1);
  try {
    const r = await api('/api/scan', { force: !!force });
    ui.polling = true;
    await pollJob(r.jobId, 'scan');
  } catch (e) {
    ui.polling = false;
    setScanUI(false);
    toast(e.message, true);
  } finally {
    btn.disabled = false;
  }
}

/** 轮询后台任务（扫描 / 分组总览），结束时返回 true；失败或中断返回 false */
async function pollJob(id, kind = 'scan') {
  while (ui.polling) {
    await sleep(650);
    let res;
    try {
      res = await api('/api/job?id=' + encodeURIComponent(id));
    } catch {
      continue;
    }
    const job = res.job;
    setScanUI(true, job.message || '处理中…', job.pct || 0);
    if (!job.done) continue;

    ui.polling = false;
    if (job.error) {
      setScanUI(false);
      if (kind === 'scan' && job.code === 'STEAM_RUNNING') {
        openSteamModal();
      } else {
        toast(job.error, true);
        if (kind === 'scan' && ['NEED_STEAM_ID', 'NEED_STEAM_KEY', 'NEED_LLM'].includes(job.code)) showTab('settings');
      }
      return false;
    }
    if (job.state) {
      S = job.state;
      if (kind === 'scan') {
        ui.expectDrafts.clear();
      }
      renderAll();
    }
    setScanUI(false);
    if (kind === 'scan' && S) {
      toast(`扫描完成：${S.stats.newCount} 款新游戏待分组，${S.stats.groupedPending} 款待首次审视`);
      if (S.stats.newCount > 0) showTab('new');
      else if (S.stats.groupedPending > 0) showTab('grouped');
    } else {
      toast(job.message || '完成');
    }
    return true;
  }
  return false;
}

async function startOverviewJob(path, body, btn) {
  if (ui.polling) {
    toast('有任务正在进行，请等它完成');
    return;
  }
  const oldLabel = btn ? btn.textContent : '';
  if (btn) {
    btn.disabled = true;
    btn.textContent = '处理中…';
  }
  try {
    if (ui.polling) {
      toast('有任务正在进行，请等它完成');
      return;
    }
    const r = await api(path, body);
    ui.polling = true;
    setScanUI(true, '准备中…', 1);
    await pollJob(r.jobId, 'overview');
  } catch (e) {
    setScanUI(false);
    toast(e.message, true);
  } finally {
    if (btn && btn.isConnected) {
      btn.disabled = false;
      btn.textContent = oldLabel;
    }
  }
}

/* ---------------- 渲染 ---------------- */
function renderAll() {
  if (!S) return;
  setPill(S.steamRunning);

  $('#statNew').textContent = S.lastScanAt ? S.stats.newCount : '–';
  $('#statGrouped').textContent = S.lastScanAt ? S.stats.groupedPending : '–';
  $('#statArchived').textContent = S.lastScanAt ? S.stats.archived : '–';
  const ownedEl = $('#statOwned');
  ownedEl.textContent = S.lastScanAt
    ? `${S.stats.owned}${S.stats.family ? '+' + S.stats.family : ''} / ${S.stats.groups}`
    : '–';
  ownedEl.title = S.lastScanAt
    ? `自有游戏 ${S.stats.owned} 款${S.stats.family ? ` + 家庭共享 ${S.stats.family} 款` : ''} / 现有分组 ${S.stats.groups} 个`
    : '';
  $('#badgeNew').textContent = S.pendingNew.length;
  $('#badgeGrouped').textContent = S.pendingGrouped.length;
  $('#badgeOverview').textContent = S.overview ? S.overview.groups.length : 0;

  renderBanners();
  renderGroupsSummary();
  renderList('new');
  renderList('grouped');
  renderOverview();
  renderHistory();
  renderIgnored();
  renderDatalist();
  fillSettings(false);
  const srcName =
    S.collectionsSource === 'cloudstorage'
      ? 'Steam 云端存储文件'
      : S.collectionsSource === 'leveldb'
        ? 'htmlcache 数据库'
        : '';
  $('#localInfo').textContent = S.collectionsUserId
    ? `上次扫描读取的 Steam 账户 ID：${S.collectionsUserId}${srcName ? `（来源：${srcName}）` : ''}；有效分组 ${S.stats.groups} 个。`
    : '';
}

function renderBanners() {
  const msgs = [];
  if (!S.setup.steamConfigured) {
    msgs.push('还差一步：先在「设置」里填写 SteamID64 和 Steam Web API Key，才能扫描库存。');
  } else if (S.config.engine === 'llm' && !S.setup.llmConfigured) {
    msgs.push('大模型配置不完整（缺少接口地址或模型名）。可以到「设置」补全，或改用「标签规则」引擎。');
  }
  $('#setupBanner').hidden = msgs.length === 0;
  $('#setupBannerText').textContent = msgs.join(' ');

  const wb = $('#warnBanner');
  if (S.warnings && S.warnings.length) {
    wb.hidden = false;
    wb.textContent = '上次扫描备注：' + S.warnings.join('；');
  } else {
    wb.hidden = true;
  }
}

function renderGroupsSummary() {
  const el = $('#groupsSummary');
  if (!S.lastScanAt) {
    el.innerHTML = '';
    return;
  }
  if (!S.groups.length) {
    el.innerHTML = '<span>Steam 里还没有可用的自定义分组：首次建议会直接提出几个新分组（标「建议新分组」），你照着在 Steam 里建即可。</span>';
    return;
  }
  el.innerHTML =
    '<span>现有分组：</span>' +
    S.groups.map((g) => `<span class="chip">${esc(g.name)} <b>${g.count}</b></span>`).join('');
}

function renderDatalist() {
  const names = new Set();
  if (S) {
    for (const g of S.allGroupNames || []) names.add(g);
    for (const it of [...S.pendingNew, ...S.pendingGrouped]) {
      if (it.suggestion && it.suggestion.group) names.add(it.suggestion.group);
    }
  }
  $('#groupList').innerHTML = [...names].map((n) => `<option value="${esc(n)}"></option>`).join('');
}

function cardHtml(item, mode) {
  const s = item.suggestion;
  const appid = item.appid;
  const group = (s && s.group) || '';
  const cur =
    mode === 'grouped'
      ? `<span class="cur-groups">· 当前分组：${(item.currentGroups || []).map((g) => `<span class="chip">${esc(g)}</span>`).join('')}</span>`
      : '';

  let suggBlock;
  if (s && s.group) {
    let verdict = '';
    if (mode === 'grouped') {
      if ((item.currentGroups || []).includes(s.group)) verdict = '<span class="chip chip-keep">建议保留当前分组</span>';
      else if (s.isNewGroup) verdict = '<span class="chip chip-new">建议新分组</span>';
      else verdict = '<span class="chip chip-move">建议换组</span>';
    } else if (s.isNewGroup) {
      verdict = '<span class="chip chip-new">建议新分组</span>';
    }
    const conf = `<span class="chip chip-conf-${esc(s.confidence)}">${confLabel(s.confidence)}</span>`;
    suggBlock = `<div class="sugg">
      <div class="sugg-row">
        <label class="sugg-label" for="grp-${appid}">建议分组</label>
        <input class="group-input" id="grp-${appid}" value="${esc(group)}" readonly tabindex="-1" title="建议分组（仅供参考，需回 Steam 里手动分组）">
        ${verdict}${conf}
      </div>
      <p class="reason">${esc(s.reason || '（没有给出理由）')}</p>
      <p class="engine-note">来源：${s.engine === 'llm' ? '大模型' : '标签规则'}${s.createdAt ? ' · ' + fmtTime(s.createdAt) : ''}</p>
    </div>`;
  } else if (s) {
    suggBlock = `<div class="sugg sugg-empty">
      <p class="reason">${esc(s.reason || '引擎没有给出建议')}</p>
      <p class="engine-note">来源：${s.engine === 'llm' ? '大模型' : '标签规则'}${s.createdAt ? ' · ' + fmtTime(s.createdAt) : ''}</p>
    </div>`;
  } else {
    suggBlock = `<div class="sugg sugg-empty"><p class="reason">还没有生成建议，可点右侧按钮单独生成。</p></div>`;
  }

  const actionLabel = s && s.group ? '重新生成' : '生成建议';
  const familyChip = item.family
    ? `<span class="chip chip-family" title="来自 Steam 家庭共享库（家庭组成员共享给你的游戏，不是你本人购买）">家庭库</span>`
    : '';
  const hintChip = item.hint
    ? `<span class="chip chip-hint" title="Steam API 仍返回这款游戏的许可证。若它是已从库里移除的测试版 / 试玩版，点「忽略」后就不再为它生成建议">${esc(item.hint)}</span>`
    : '';
  const ackBtn =
    mode === 'grouped'
      ? `<button class="btn btn-sm" data-act="ack" data-appid="${appid}" type="button" title="标为已看过，之后不再出现在首次审视里">已看过</button>`
      : '';
  const ignoreBtn = `<button class="btn btn-sm btn-ghost" data-act="ignore" data-appid="${appid}" type="button" title="不再为这款游戏生成建议；可在 设置 → 数据 里取消忽略">忽略</button>`;
  return `<article class="card" data-appid="${appid}" data-mode="${mode}">
    <div class="card-media"><img loading="lazy" src="${esc(item.headerUrl)}" alt="" onerror="this.classList.add('broken')"></div>
    <div class="card-body">
      <div class="card-head">
        <h3 title="${esc(item.name)}">${esc(item.name)}</h3>
        <span class="appid">#${appid}</span>
      </div>
      <div class="card-meta"><span>时长 ${fmtPlaytime(item.playtime)}</span>${familyChip}${cur}${hintChip}</div>
      ${suggBlock}
      <div class="card-actions">
        <button class="btn btn-sm" data-act="regen" data-appid="${appid}" data-mode="${mode}" type="button">${actionLabel}</button>
        ${ackBtn}
        ${ignoreBtn}
      </div>
    </div>
  </article>`;
}

function renderList(mode) {
  const items = mode === 'new' ? S.pendingNew : S.pendingGrouped;
  const el = mode === 'new' ? $('#listNew') : $('#listGrouped');

  if (!S.lastScanAt) {
    el.innerHTML = `<div class="empty"><b>还没有扫描过</b>先在「设置」里填好 Steam 信息，退出 Steam 后点右上角「扫描并生成建议」。</div>`;
  } else if (!items.length) {
    el.innerHTML =
      mode === 'new'
        ? `<div class="empty"><b>没有未分组的新游戏</b>库存里的游戏都已经在某个分组里了，这里暂时不用处理。</div>`
        : `<div class="empty"><b>没有需要首次审视的游戏</b>已分组的游戏都已经给过一次建议，之后不会再出现。</div>`;
  } else {
    el.innerHTML = items.map((it) => cardHtml(it, mode)).join('');
  }

  if (mode === 'grouped') {
    const d = S.stats.groupedDeferred || 0;
    const dn = $('#deferredNote');
    dn.hidden = !d;
    dn.textContent = d
      ? `还有 ${d} 款已分组游戏排在本轮上限（${S.config.scan.groupedPerRun} 款）之外，下次扫描会继续做首次审视；可在「设置 → 扫描与提示」里调整上限。`
      : '';
  }
}

/* ---------------- 分组总览 ---------------- */
function ovAnalysisHtml(g) {
  const a = g.analysis;
  if (!a) return '';
  const renamed = a.suggestedName && a.suggestedName !== g.name;
  const moveRows = a.moves
    .map(
      (m) => `<li class="an-row">
        <div class="an-row-main">
          <b>${esc(m.name)}</b><span class="appid">#${m.appid}</span>
          <span class="an-arrow">→</span>
          <span class="chip chip-move">${esc(m.toGroup)}${m.isNewGroup ? ' · 建议新分组' : ''}</span>
        </div>
        <p class="reason">${esc(m.reason)}</p>
      </li>`,
    )
    .join('');
  const addRows = a.adds
    .map(
      (m) => `<li class="an-row">
        <div class="an-row-main">
          <b>${esc(m.name)}</b><span class="appid">#${m.appid}</span>
          <span class="an-arrow">→</span>
          <span class="chip chip-keep">加入「${esc(g.name)}」</span>
        </div>
        <p class="reason">${esc(m.reason)}</p>
      </li>`,
    )
    .join('');
  const skipChips = a.skips
    .map((m) => `<span class="chip" title="${esc(m.reason)}">${esc(m.name)}</span>`)
    .join('');
  const hasPlan = a.moves.length || a.adds.length;
  const planBtn = hasPlan
    ? `<button class="btn btn-sm btn-primary" data-ov="copy-plan" data-group="${esc(g.name)}" type="button">复制调整清单（${a.moves.length + a.adds.length} 条）</button>`
    : '<span class="field-hint">按新预期：组内游戏都保留，也没有新游戏需要加入本组。</span>';

  return `<div class="an">
    <div class="an-head">
      <div class="an-name-row">
        <span class="an-label">组名建议</span>
        <b class="an-name">${esc(a.suggestedName)}</b>
        ${renamed ? '<span class="chip chip-new">建议改名</span>' : '<span class="chip">与现名相同</span>'}
        <button class="btn btn-sm" data-ov="copy-name" data-group="${esc(g.name)}" type="button">复制组名</button>
        ${a.stale ? '<span class="chip chip-warn">分组成员已变化，结果可能已过时，可重新分析</span>' : ''}
      </div>
      ${a.nameReason ? `<p class="reason">${esc(a.nameReason)}</p>` : ''}
    </div>
    ${a.description ? `<p class="an-desc"><span class="an-label">按预期更新的分类描述：</span>${esc(a.description)}</p>` : ''}
    <p class="engine-note">按你的预期“${esc(g.expectation)}”分析 · ${fmtTime(a.at)}</p>
    <div class="an-stats">
      <span class="chip">保留 ${a.keepCount} 款</span>
      <span class="chip${a.moveCount ? ' chip-move' : ''}">建议移出 ${a.moveCount} 款</span>
      <span class="chip${a.addCount ? ' chip-keep' : ''}">新游戏加入 ${a.addCount} 款</span>
      <span class="chip">新游戏不加入 ${a.skipCount} 款</span>
    </div>
    ${a.moves.length ? `<h4 class="an-h">建议移出「${esc(g.name)}」的游戏（${a.moves.length}）</h4><ul class="an-list">${moveRows}</ul>` : ''}
    ${a.adds.length ? `<h4 class="an-h">建议加入「${esc(g.name)}」的新游戏（${a.adds.length}）</h4><ul class="an-list">${addRows}</ul>` : ''}
    ${a.skips.length ? `<h4 class="an-h">不加入本组的新游戏（${a.skipCount}）</h4><div class="an-skips">${skipChips}</div>` : ''}
    <div class="an-actions">${planBtn}</div>
  </div>`;
}

function ovGroupHtml(g) {
  const open = ui.openExpect.has(g.name) || (!!g.expectation && !g.analysis);
  const descBlock = g.description
    ? `<p class="ov-desc">${esc(g.description)}</p>
       <p class="engine-note">分类描述 · 来源：${g.descSource === 'llm' ? '大模型' : '标签统计'}${g.descAt ? ' · ' + fmtTime(g.descAt) : ''}${g.descriptionStale ? ' <span class="chip chip-warn">分组成员已变动，描述可能过期</span>' : ''}</p>`
    : `<p class="ov-desc ov-desc-empty">还没有分类描述。点右侧「生成描述」${S.config.engine === 'llm' ? '让大模型概括这个组实际在收什么游戏' : '按标签统计概括这个组'}。</p>`;

  const gamesHtml = g.games
    .map(
      (x) => `<span class="gitem" title="${esc(x.name)} · ${fmtPlaytime(x.playtime)}${x.family ? ' · 家庭库' : ''}">
        <img loading="lazy" src="${esc(x.headerUrl)}" alt="" onerror="this.style.visibility='hidden'">
        <span class="gname">${esc(x.name)}</span>${x.family ? '<span class="gfamily" title="来自 Steam 家庭共享库">家庭库</span>' : ''}
        <span class="gtime">${fmtPlaytime(x.playtime)}</span>
      </span>`,
    )
    .join('');

  const removedCount = g.removedCount != null ? g.removedCount : g.notOwnedCount || 0;
  const removedHtml = removedCount
    ? `<details class="removed-details" data-group="${esc(g.name)}"${ui.openRemoved.has(g.name) ? ' open' : ''}>
        <summary>
          <span class="chip chip-removed">另 <b>${removedCount}</b> 条已移除/失效的残留条目（不参与统计）</span>
          <span class="removed-more">展开名单</span>
        </summary>
        <div class="removed-body">
          <p class="field-hint">这些 appid 仍在 Steam 收藏里，但已不在账户库存——常见于喜加一领取后通过客服移除、退款或共享失效，只在本地缓存里留有痕迹。程序只标出、不改 Steam 分组，它们不参与分组建议、分类描述、预期分析与计数。<b>清理方法：</b>这些条目在 Steam 库里已不显示，无法从收藏页面单独拖出；要彻底清掉，只能在 Steam 里删除/解散这个收藏，再按组内现有游戏重新建一个同名收藏并手动分组（可参考本页上方的组内游戏名单）。不清理也不影响本程序的统计与建议。</p>
          <div class="removed-list">${(g.removed || [])
            .map(
              (x) => `<span class="removed-item" title="appid ${x.appid}">
                <span class="removed-name">${esc(x.name || '名称未查到')}</span><span class="removed-id">#${x.appid}</span>
              </span>`,
            )
            .join('')}</div>
        </div>
      </details>`
    : '';
  const expValue = ui.expectDrafts.has(g.name) ? ui.expectDrafts.get(g.name) : g.expectation || '';

  return `<section class="ov-group" data-group="${esc(g.name)}">
    <div class="ov-head">
      <div class="ov-title-wrap">
        <h3>${esc(g.name)} <span class="chip"><b>${g.count}</b> 款</span></h3>
        ${removedHtml}
        ${descBlock}
      </div>
      <div class="ov-actions">
        <button class="btn btn-sm" data-ov="describe" data-group="${esc(g.name)}" type="button">${g.description ? '重新生成描述' : '生成描述'}</button>
      </div>
    </div>
    ${ovAnalysisHtml(g)}
    <details class="expect-details" data-group="${esc(g.name)}"${open ? ' open' : ''}>
      <summary>${g.expectation && g.analysis ? '修改我的预期 / 重新分析' : '描述与预期不符？写下你的预期，让 AI 给组名建议并重新分类'}</summary>
      <div class="expect-body">
        <textarea class="expect-input" data-group="${esc(g.name)}" rows="2" placeholder="例如：这个组只收能双人同屏或联机的合作游戏；单人的、纯线上对战的不算。">${esc(expValue)}</textarea>
        <div class="field-row">
          <button class="btn btn-sm btn-primary" data-ov="analyze" data-group="${esc(g.name)}" type="button">${g.analysis ? '按新预期重新分析' : '按预期分析并重新分类'}</button>
          <span class="field-hint">会按你的预期给出组名建议，并重新判断组内 ${g.count} 款游戏的去留，以及未分组的 ${S.overview.ungroupedCount} 款新游戏要不要加入本组。</span>
        </div>
      </div>
    </details>
    <div class="ov-games">
      <p class="ov-games-title">组内游戏（${g.count} 款，按游玩时长排序）</p>
      <div class="ov-grid">${gamesHtml}</div>
    </div>
  </section>`;
}

function renderOverview() {
  const el = $('#overviewList');
  if (!el) return;
  const ov = S.overview;
  if (!S.lastScanAt || !ov) {
    el.innerHTML = `<div class="empty"><b>还没有扫描过</b>先完成一次扫描，这里会按分组列出库存里的全部游戏。</div>`;
    return;
  }
  if (!ov.groups.length) {
    el.innerHTML = `<div class="empty"><b>还没有带库存游戏的自定义分组</b>先在 Steam 里建几个分组并扫描一次，或先看「新游戏」里的建议。</div>`;
    return;
  }
  const topBar = ov.ungrouped.length
    ? `<div class="ov-top"><span>未分组的新游戏 <b>${ov.ungrouped.length}</b> 款（每个组按预期分析时会一并判断是否该加入）：</span>${ov.ungrouped.map((x) => `<span class="chip"${x.family ? ' title="来自 Steam 家庭共享库"' : ''}>${esc(x.name)}${x.family ? ' <b>家庭库</b>' : ''}</span>`).join('')}</div>`
    : `<div class="ov-top"><span>库存里的 ${ov.totalOwned} 款游戏都在某个分组里。</span></div>`;
  const removedNote = ov.removedTotal
    ? `另有 <b>${ov.removedTotal}</b> 条已移除/失效的残留条目仍留在 Steam 分组里（不参与统计，可在对应分组里展开名单）。`
    : '';
  el.innerHTML =
    topBar +
    `<p class="hint ov-total">共 ${ov.groups.length} 个分组，覆盖已分组的 ${ov.groupedCount} 款游戏；每个分组统计自有游戏 + 已读取的家庭共享库游戏（家庭库需要先在设置里填令牌）。${removedNote}</p>` +
    ov.groups.map(ovGroupHtml).join('');

  $$('.expect-details', el).forEach((d) => {
    d.addEventListener('toggle', () => {
      if (d.open) ui.openExpect.add(d.dataset.group);
      else ui.openExpect.delete(d.dataset.group);
    });
  });
  $$('.removed-details', el).forEach((d) => {
    d.addEventListener('toggle', () => {
      if (d.open) ui.openRemoved.add(d.dataset.group);
      else ui.openRemoved.delete(d.dataset.group);
    });
  });
}

function ovPlanText(g) {
  const a = g.analysis;
  if (!a) return '';
  const lines = [`【「${g.name}」按预期调整清单】`];
  if (a.suggestedName && a.suggestedName !== g.name) {
    lines.push(`组名建议：${g.name} → ${a.suggestedName}${a.nameReason ? `（${a.nameReason}）` : ''}`);
  } else {
    lines.push(`组名建议：保持「${g.name}」${a.nameReason ? `（${a.nameReason}）` : ''}`);
  }
  lines.push(`你的预期：${g.expectation}`);
  if (a.moves.length) {
    lines.push('', '从本组移出：');
    for (const m of a.moves) {
      lines.push(`- ${m.name} (${m.appid}) → ${m.toGroup}${m.isNewGroup ? '（新分组）' : ''}｜${m.reason}`);
    }
  }
  if (a.adds.length) {
    lines.push('', '新游戏加入本组：');
    for (const m of a.adds) {
      lines.push(`- ${m.name} (${m.appid}) → 加入「${g.name}」｜${m.reason}`);
    }
  }
  if (!a.moves.length && !a.adds.length) lines.push('', '无需调整：组内游戏都保留，新游戏都不加入。');
  return lines.join('\n');
}

function findOverviewGroup(name) {
  return S && S.overview ? S.overview.groups.find((g) => g.name === name) : null;
}

function handleOverviewAction(btn) {
  const act = btn.dataset.ov;
  const name = btn.dataset.group || '';
  const group = findOverviewGroup(name);
  if (act === 'describe') {
    startOverviewJob('/api/overview/describe', { names: [name], force: true }, btn);
  } else if (act === 'analyze') {
    const box = btn.closest('.expect-body');
    const input = box ? $('.expect-input', box) : null;
    const expectation = input ? input.value.trim() : '';
    if (!expectation) {
      toast('请先写下你对这个组的预期，例如：这个组只收能双人同屏的合作游戏');
      if (input) input.focus();
      return;
    }
    startOverviewJob('/api/overview/analyze', { name, expectation }, btn);
  } else if (act === 'copy-name') {
    const t = group && group.analysis ? group.analysis.suggestedName : '';
    if (!t) return;
    copyText(t).then(() => toast(`已复制组名建议：${t}`));
  } else if (act === 'copy-plan') {
    if (!group) return;
    const t = ovPlanText(group);
    copyText(t).then(() => toast(`已复制「${name}」的调整清单，回到 Steam 里照着改即可`));
  }
}

function renderHistory() {
  const body = $('#historyBody');
  if (!S.history.length) {
    body.innerHTML = '<tr><td colspan="9" style="text-align:center;color:var(--text-2);padding:26px">还没有扫描记录</td></tr>';
    return;
  }
  body.innerHTML = S.history
    .map(
      (r) => `<tr>
        <td class="num">${fmtTime(r.at)}</td>
        <td>${r.engine === 'llm' ? '大模型' : '标签规则'}</td>
        <td class="num">${r.owned}</td>
        <td class="num">${r.familyCount ?? 0}</td>
        <td class="num">${r.newCount}</td>
        <td class="num">${r.groupedSuggested} / ${r.groupedDeferred}</td>
        <td class="num">${r.generated} / ${r.reused} / ${r.failed}</td>
        <td class="num">${r.metaUsed ?? 0}</td>
        <td class="notes">${esc((r.notes || []).join('；') || '—')}</td>
      </tr>`,
    )
    .join('');
}

/* ---------------- 复制 ---------------- */
async function copyText(text) {
  try {
    await navigator.clipboard.writeText(text);
  } catch {
    const ta = document.createElement('textarea');
    ta.value = text;
    ta.style.position = 'fixed';
    ta.style.opacity = '0';
    document.body.appendChild(ta);
    ta.select();
    try {
      document.execCommand('copy');
    } catch {}
    ta.remove();
  }
}

async function regen(appid, mode, btn) {
  const oldLabel = btn.textContent;
  btn.disabled = true;
  btn.textContent = '生成中…';
  try {
    const r = await api('/api/resuggest', { appid });
    if (r.state) {
      S = r.state;
      renderAll();
    }
    toast('已重新生成建议');
  } catch (e) {
    toast(e.message, true);
    btn.disabled = false;
    btn.textContent = oldLabel;
  }
}

async function ackItem(appid) {
  try {
    const r = await api('/api/ack', { appid });
    if (r.state) {
      S = r.state;
      renderAll();
    }
    toast('已标为看过，这款游戏之后不再出现在「首次审视」里');
  } catch (e) {
    toast(e.message, true);
  }
}

async function ignoreItem(appid, name) {
  try {
    const r = await api('/api/ignore', { appid });
    if (r.state) {
      S = r.state;
      renderAll();
    }
    toast(`已忽略《${name || appid}》，之后不再为它生成建议（可在 设置 → 数据 里取消忽略）`);
  } catch (e) {
    toast(e.message, true);
  }
}

async function unignoreItem(appid, name) {
  try {
    const r = await api('/api/unignore', { appid });
    if (r.state) {
      S = r.state;
      renderAll();
    }
    toast(`已取消忽略《${name || appid}》，下次扫描会重新给出建议`);
  } catch (e) {
    toast(e.message, true);
  }
}

function renderIgnored() {
  const list = $('#ignoredList');
  const cnt = $('#ignoredCount');
  if (!list || !cnt) return;
  const items = (S && S.ignoredGames) || [];
  cnt.textContent = items.length;
  if (!items.length) {
    list.innerHTML = '<p class="field-hint">还没有忽略任何游戏。</p>';
    return;
  }
  list.innerHTML = items
    .map(
      (g) => `<div class="ignored-row">
        <span class="ignored-name" title="${esc(g.name)}">${esc(g.name)}</span>
        <span class="appid">#${g.appid}</span>
        <span class="ignored-time">${g.at ? '忽略于 ' + fmtTime(g.at) : ''}</span>
        <button class="btn btn-sm" data-act="unignore" data-appid="${g.appid}" data-name="${esc(g.name)}" type="button">取消忽略</button>
      </div>`,
    )
    .join('');
}

/* ---------------- 设置 ---------------- */
function currentEngine() {
  const el = $('input[name="engine"]:checked');
  return el ? el.value : 'llm';
}

function toggleEngineAreas() {
  const eng = currentEngine();
  $('#llmArea').hidden = eng !== 'llm';
  $('#rulesArea').hidden = eng !== 'rules';
}

function detectPreset(baseUrl) {
  const u = String(baseUrl || '').replace(/\/+$/, '');
  for (const [k, p] of Object.entries(PRESETS)) {
    if (p && p.baseUrl.replace(/\/+$/, '') === u) return k;
  }
  return 'custom';
}

function fillSettings(force = false) {
  if (!S || (ui.settingsDirty && !force)) return;
  const c = S.config;
  const l = c.llm || {};
  $('#steamId64').value = c.steamId64 || '';
  $('#steamApiKey').value = c.steamApiKey || '';
  $('#leveldbUser').value = c.leveldbUser || '';

  const hint = $('#detectedHint');
  if (S.detectedSteamId) {
    hint.hidden = false;
    hint.innerHTML = `检测到本机最近登录的 SteamID64：<b>${esc(S.detectedSteamId)}</b> <button type="button" class="btn btn-sm" id="btnUseDetected">填入</button>`;
  } else {
    hint.hidden = false;
    hint.textContent = S.lastScanAt ? '' : '没有自动检测到 SteamID64（Steam 未安装或未登录过），请手动填写。';
  }

  $$('input[name="engine"]').forEach((r) => {
    r.checked = r.value === c.engine;
  });
  toggleEngineAreas();

  const preset = detectPreset(l.baseUrl);
  $('#llmPreset').value = preset;
  $('#llmBaseUrl').value = l.baseUrl || '';
  $('#llmModel').value = l.model || '';
  $('#llmApiKey').value = l.apiKey || '';
  $('#llmExtraRules').value = l.extraRules || '';
  $('#llmSystemPrompt').value = l.systemPrompt || '';
  $('#llmUserTemplate').value = l.userPromptTemplate || '';
  $('#llmSystemPrompt').classList.add('code');
  $('#llmUserTemplate').classList.add('code');

  $('#rulesMinScore').value = (c.rules && c.rules.minScore) ?? 0.1;
  $('#scanGrouped').value = c.scan.groupedPerRun ?? 20;
  $('#scanBatch').value = c.scan.batchSize ?? 20;
  $('#scanMeta').value = c.scan.metaPerRun ?? 36;
  $('#ignoreCollections').value = (c.ignoreCollections || []).join(', ');
  $('#familyToken').value = c.familyToken || '';

  const fi = S.familyInfo || {};
  const ft = S.familyToken || {};
  const bits = [];
  if (fi.fetchedAt) {
    bits.push(
      `上次读取：${fmtTime(fi.fetchedAt)}${fi.groupName ? ` · 家庭组「${fi.groupName}」` : ''}${fi.memberCount ? `（${fi.memberCount} 人）` : ''} · 当前生效的家庭库游戏 ${fi.count} 款`,
    );
  } else {
    bits.push('还没有读取过家庭库名单。');
  }
  if (ft.present) {
    if (ft.ok) bits.push(`令牌${ft.expAt ? `有效期至 ${fmtTime(ft.expAt)}` : '有效'}`);
    else bits.push(`令牌${ft.expired ? '已过期' : '无效'}${ft.error ? `（${ft.error}）` : ''}，请更新`);
  } else {
    bits.push('未填写令牌（不读取家庭共享库）');
  }
  $('#familyInfo').textContent = bits.join('；');

  ui.settingsDirty = false;
}

function settingsPayload() {
  const val = (id) => $(id).value.trim();
  return {
    steamId64: val('#steamId64'),
    steamApiKey: val('#steamApiKey'),
    leveldbUser: val('#leveldbUser'),
    familyToken: val('#familyToken'),
    engine: currentEngine(),
    llm: {
      baseUrl: val('#llmBaseUrl'),
      model: val('#llmModel'),
      apiKey: val('#llmApiKey'),
      systemPrompt: $('#llmSystemPrompt').value,
      userPromptTemplate: $('#llmUserTemplate').value,
      extraRules: $('#llmExtraRules').value,
    },
    rules: { minScore: Number($('#rulesMinScore').value) },
    scan: {
      groupedPerRun: Number($('#scanGrouped').value),
      batchSize: Number($('#scanBatch').value),
      metaPerRun: Number($('#scanMeta').value),
    },
    ignoreCollections: val('#ignoreCollections')
      .split(/[,，\n]/)
      .map((x) => x.trim())
      .filter(Boolean),
  };
}

async function saveSettings() {
  try {
    const body = settingsPayload();
    const r = await api('/api/settings', body);
    S = r.state;
    ui.settingsDirty = false;
    renderAll();
    fillSettings(true);
    toast('设置已保存');
  } catch (e) {
    toast(e.message, true);
  }
}

async function testSteam() {
  const el = $('#steamTestResult');
  el.className = 'test-result';
  el.textContent = '测试中…';
  try {
    const r = await api('/api/test/steam', {
      steamApiKey: $('#steamApiKey').value.trim(),
      steamId64: $('#steamId64').value.trim(),
    });
    el.textContent = r.ok ? r.message : '失败：' + r.error;
    el.className = 'test-result ' + (r.ok ? 'ok' : 'err');
  } catch (e) {
    el.textContent = '失败：' + e.message;
    el.className = 'test-result err';
  }
}

async function testFamily() {
  const el = $('#familyTestResult');
  el.className = 'test-result';
  el.textContent = '测试中…';
  try {
    const r = await api('/api/test/family', {
      familyToken: $('#familyToken').value.trim(),
      steamId64: $('#steamId64').value.trim(),
      steamApiKey: $('#steamApiKey').value.trim(),
    });
    el.textContent = r.ok ? r.message : '失败：' + r.error;
    el.className = 'test-result ' + (r.ok ? 'ok' : 'err');
  } catch (e) {
    el.textContent = '失败：' + e.message;
    el.className = 'test-result err';
  }
}

async function testLlm() {
  const el = $('#llmTestResult');
  el.className = 'test-result';
  el.textContent = '测试中…';
  try {
    const r = await api('/api/test/llm', {
      llm: {
        baseUrl: $('#llmBaseUrl').value.trim(),
        model: $('#llmModel').value.trim(),
        apiKey: $('#llmApiKey').value.trim(),
        systemPrompt: $('#llmSystemPrompt').value,
        userPromptTemplate: $('#llmUserTemplate').value,
        extraRules: $('#llmExtraRules').value,
      },
    });
    el.textContent = r.ok ? r.message : '失败：' + r.error;
    el.className = 'test-result ' + (r.ok ? 'ok' : 'err');
  } catch (e) {
    el.textContent = '失败：' + e.message;
    el.className = 'test-result err';
  }
}

async function restorePrompts() {
  try {
    const d = await api('/api/defaults');
    $('#llmSystemPrompt').value = d.systemPrompt;
    $('#llmUserTemplate').value = d.userPromptTemplate;
    ui.settingsDirty = true;
    toast('已恢复默认提示词，记得点「保存设置」');
  } catch (e) {
    toast(e.message, true);
  }
}

async function quitApp() {
  if (!confirm('退出 Steam 分组助手？\n\n退出后后台服务会停止，本页面不能再操作；下次右键工具目录里的「launcher.ps1」→「使用 PowerShell 运行」即可重新打开。')) return;
  try {
    await api('/api/shutdown', {});
    document.body.innerHTML =
      '<div class="bye-card"><h1>Steam 分组助手已退出</h1><p>后台服务已经停止，可以关闭这个页面了。</p><p>下次右键工具目录里的「launcher.ps1」→「使用 PowerShell 运行」即可重新打开；如果页面上有没来得及保存的设置修改，需要重新打开后再改。</p></div>';
  } catch (e) {
    toast(e.message, true);
  }
}

async function doReset(scope) {
  try {
    const r = await api('/api/reset', { scope });
    S = r.state;
    renderAll();
    toast(scope === 'grouped' ? '已清除「首次审视」记录' : '已清空全部建议与历史');
  } catch (e) {
    toast(e.message, true);
  }
}

/* ---------------- 标签页 ---------------- */
function showTab(name) {
  ui.tab = name;
  $$('.tab').forEach((t) => t.classList.toggle('active', t.dataset.tab === name));
  for (const t of ['new', 'grouped', 'overview', 'history', 'settings']) {
    $(`#panel-${t}`).hidden = t !== name;
  }
  if (name === 'settings') fillSettings(false);
}

/* ---------------- 事件绑定 ---------------- */
function bindEvents() {
  $('#btnScan').addEventListener('click', () => doScan(false));
  $('#btnForceScan').addEventListener('click', () => {
    if (confirm('重新扫描并强制重新生成所有待处理游戏的建议？\n\n会再次调用大模型（或商店接口），可能产生费用。')) doScan(true);
  });
  $('#bannerSettings').addEventListener('click', () => showTab('settings'));

  $$('.tab').forEach((t) => t.addEventListener('click', () => showTab(t.dataset.tab)));

  // 分组总览 / 卡片上的重新生成、已看过、忽略
  document.addEventListener('click', (e) => {
    const ov = e.target.closest('[data-ov]');
    if (ov) {
      handleOverviewAction(ov);
      return;
    }
    const act = e.target.closest('[data-act]');
    if (!act) return;
    const appid = Number(act.dataset.appid);
    const mode = act.dataset.mode;
    const kind = act.dataset.act;
    if (kind === 'regen') regen(appid, mode, act);
    if (kind === 'ack') ackItem(appid);
    if (kind === 'ignore') {
      const it = [...S.pendingNew, ...S.pendingGrouped].find((x) => x.appid === appid);
      ignoreItem(appid, it ? it.name : '');
    }
    if (kind === 'unignore') unignoreItem(appid, act.dataset.name || '');
  });

  $('#btnDescribeAll').addEventListener('click', () => startOverviewJob('/api/overview/describe', {}, $('#btnDescribeAll')));

  document.addEventListener('input', (e) => {
    const t = e.target;
    if (t.classList && t.classList.contains('expect-input')) {
      ui.expectDrafts.set(t.dataset.group, t.value);
    }
    if (t.closest && t.closest('#panel-settings')) ui.settingsDirty = true;
  });
  document.addEventListener('change', (e) => {
    const t = e.target;
    if (t.closest && t.closest('#panel-settings')) ui.settingsDirty = true;
    if (t.name === 'engine') toggleEngineAreas();
  });

  // 设置页按钮
  $('#btnSaveTop').addEventListener('click', saveSettings);
  $('#btnTestSteam').addEventListener('click', testSteam);
  $('#btnTestFamily').addEventListener('click', testFamily);
  $('#btnTestLlm').addEventListener('click', testLlm);
  $('#btnRestorePrompts').addEventListener('click', restorePrompts);
  $('#llmPreset').addEventListener('change', () => {
    const p = PRESETS[$('#llmPreset').value];
    if (p) {
      $('#llmBaseUrl').value = p.baseUrl;
      $('#llmModel').value = p.model;
    }
    ui.settingsDirty = true;
  });

  $('#btnResetGrouped').addEventListener('click', () => {
    if (confirm('清除所有「首次审视」记录？\n\n之后所有已分组的游戏会在后续扫描中重新被提示一次。')) doReset('grouped');
  });
  $('#btnResetAll').addEventListener('click', () => {
    if (confirm('清空全部建议与历史？\n\n包括新游戏已经生成过的建议，下次扫描会重新生成（可能再次调用大模型）。')) doReset('all');
  });
  $('#btnQuitTop').addEventListener('click', quitApp);

  // 自动检测到的 SteamID 一键填入
  document.addEventListener('click', (e) => {
    if (e.target && e.target.id === 'btnUseDetected' && S && S.detectedSteamId) {
      $('#steamId64').value = S.detectedSteamId;
      ui.settingsDirty = true;
      toast('已填入检测到的 SteamID64');
    }
  });

  // Steam 退出提示弹窗
  $('#btnRecheck').addEventListener('click', refreshSteamPill);
  $('#btnCloseModal').addEventListener('click', closeSteamModal);

  // ESC 关闭弹窗
  document.addEventListener('keydown', (e) => {
    if (e.key === 'Escape' && ui.modalWanted) closeSteamModal();
  });
}

async function init() {
  bindEvents();
  try {
    S = await api('/api/state');
    renderAll();
  } catch (e) {
    toast('读取状态失败：' + e.message, true);
  }
  refreshSteamPill();
  setInterval(refreshSteamPill, 4000);
}

init();
