/* 所有渲染逻辑（把状态 S 画到页面上）与设置表单填充；不绑定事件、不发写请求 */
import {
  $,
  $$,
  S,
  setS,
  ui,
  esc,
  api,
  fmtPlaytime,
  fmtTime,
  confLabel,
  setPill,
  PRESETS,
  APPLY_KINDS,
} from './core.js';

export async function refreshState() {
  try {
    const r = await api('/api/state');
    if (r && r.ok) {
      setS(r);
      renderAll();
    }
  } catch {}
}

/* ---------------- 渲染总入口 ---------------- */
export function renderAll() {
  if (!S) return;
  setPill(S.steamRunning);

  const totalPending = S.pendingNew.length + S.pendingGrouped.length;
  const statPendingEl = $('#statPending');
  statPendingEl.textContent = S.lastScanAt ? totalPending : '–';
  const statPendingCard = statPendingEl.closest('.stat');
  if (statPendingCard) {
    statPendingCard.title = S.lastScanAt
      ? `未分组 ${S.pendingNew.length} 款 + 已分组 · 待确认 ${S.pendingGrouped.length} 款（点击查看）`
      : '查看「待处理」';
  }
  $('#statArchived').textContent = S.lastScanAt ? S.stats.archived : '–';
  const ownedEl = $('#statOwned');
  ownedEl.textContent = S.lastScanAt ? `${S.stats.owned}${S.stats.family ? '+' + S.stats.family : ''} / ${S.stats.groups}` : '–';
  ownedEl.title = S.lastScanAt
    ? `自有游戏 ${S.stats.owned} 款${S.stats.family ? ` + 家庭共享 ${S.stats.family} 款` : ''} / 现有分组 ${S.stats.groups} 个`
    : '';
  $('#badgePending').textContent = S.pendingNew.length + S.pendingGrouped.length;
  const countNewEl = $('#countNew');
  if (countNewEl) countNewEl.textContent = `${S.pendingNew.length} 款`;
  const countGroupedEl = $('#countGrouped');
  if (countGroupedEl) countGroupedEl.textContent = `${S.pendingGrouped.length} 款`;
  $('#badgeOverview').textContent = S.overview ? S.overview.groups.length : 0;

  // 清掉已经不在待办里的勾选，避免勾选数对不上
  const valid = new Set([
    ...S.pendingNew.map((it) => 'new:' + it.appid),
    ...S.pendingGrouped.map((it) => 'grouped:' + it.appid),
  ]);
  for (const k of [...ui.picked]) if (!valid.has(k)) ui.picked.delete(k);

  closeGroupMenu();
  renderBanners();
  renderGroupsSummary();
  renderList('new');
  renderList('grouped');
  updatePickedButtons();
  renderOverview();
  renderHistory();
  renderIgnored();
  renderRegroupRules();
  renderRegroupPlan();
  renderBackups();
  renderApplies();
  fillSettings(false);
  const srcName =
    S.collectionsSource === 'cloudstorage'
      ? 'Steam 云端存储文件'
      : S.collectionsSource === 'leveldb'
        ? 'htmlcache 数据库'
        : '';
  $('#localInfo').textContent = S.collectionsUserId
    ? `本地账户 ${S.collectionsUserId}${srcName ? `（${srcName}）` : ''} · ${S.stats.groups} 个分组`
    : '';
}

/** 每块右上角的「采用所选（N）」按钮：有勾选才显示 */
export function updatePickedButtons() {
  if (!S) return;
  for (const mode of ['new', 'grouped']) {
    const items = mode === 'new' ? S.pendingNew || [] : S.pendingGrouped || [];
    let count = 0;
    for (const it of items) if (ui.picked.has(mode + ':' + it.appid)) count++;
    const btn = $(mode === 'new' ? '#btnApplyPickedNew' : '#btnApplyPickedGrouped');
    if (!btn) continue;
    btn.hidden = count === 0;
    btn.disabled = count === 0;
    btn.textContent = `采用所选（${count}）`;
  }
}

export function renderBanners() {
  const msgs = [];
  if (!S.setup.steamConfigured) {
    msgs.push('先在「设置」填写 SteamID64 与 API Key。');
  } else if (S.config.engine === 'llm' && !S.setup.llmConfigured) {
    msgs.push('大模型配置不完整（缺少接口地址或模型名），可补全设置或改用标签规则。');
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

export function renderGroupsSummary() {
  const el = $('#groupsSummary');
  if (!S.lastScanAt) {
    el.innerHTML = '';
    return;
  }
  if (!S.groups.length) {
    el.innerHTML =
      '<span>Steam 里还没有自定义分组，新分组需按建议在 Steam 里新建。</span>';
    return;
  }
  el.innerHTML =
    '<span>现有分组：</span>' + S.groups.map((g) => `<span class="chip">${esc(g.name)} <b>${g.count}</b></span>`).join('');
}

/** 建议分组下拉：列出当前全部分组名（已有分组 + 已有建议里的组名），输入框可直接改或输入新组名 */
export function groupOptions() {
  const names = new Set();
  if (S) {
    for (const g of S.allGroupNames || []) names.add(g);
    for (const it of [...(S.pendingNew || []), ...(S.pendingGrouped || [])]) {
      if (it.suggestion && it.suggestion.group) names.add(it.suggestion.group);
    }
  }
  return [...names].filter(Boolean);
}

export function closeGroupMenu() {
  const menu = $('#groupMenu');
  if (menu) {
    menu.hidden = true;
    menu.innerHTML = '';
  }
}

export function openGroupMenu(input) {
  const menu = $('#groupMenu');
  if (!menu || !input) return;
  const names = groupOptions();
  if (!names.length) {
    closeGroupMenu();
    return;
  }
  const cur = String(input.value || '').trim();
  menu.innerHTML = names
    .map((n) => `<button type="button" class="group-option${n === cur ? ' active' : ''}" role="option" data-value="${esc(n)}">${esc(n)}</button>`)
    .join('');
  menu.hidden = false;
  const r = input.getBoundingClientRect();
  const width = Math.min(Math.max(r.width, 160), 280);
  const left = Math.max(8, Math.min(r.left, window.innerWidth - width - 8));
  const mh = Math.min(menu.scrollHeight || 0, 232);
  let top = r.bottom + 4;
  if (top + mh > window.innerHeight - 8) top = Math.max(8, r.top - mh - 4);
  menu.style.width = width + 'px';
  menu.style.left = left + 'px';
  menu.style.top = top + 'px';
}

export function cardHtml(item, mode) {
  const s = item.suggestion;
  const appid = item.appid;
  const group = (s && s.group) || '';
  const picked = ui.picked.has(mode + ':' + appid);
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
        <input class="group-input" id="grp-${appid}" value="${esc(group)}" data-orig="${esc(group)}" autocomplete="off" title="选择或输入分组名">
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
      ? `<button class="btn btn-sm" data-act="ack" data-appid="${appid}" type="button" title="归档，不再出现在「待确认」里">归档</button>`
      : '';
  const ignoreBtn = `<button class="btn btn-sm btn-ghost" data-act="ignore" data-appid="${appid}" type="button" title="不再生成建议（可在设置里取消忽略）">忽略</button>`;
  const pickBox =
    s && s.group
      ? `<label class="pick-wrap" title="用「采用所选」批量处理"><input class="pick" type="checkbox" data-appid="${appid}" data-mode="${mode}"${picked ? ' checked' : ''}><span>选择</span></label>`
      : '';
  let applyBtn = '';
  if (s && s.group && mode === 'new') {
    applyBtn = `<button class="btn btn-sm btn-primary" data-act="apply" data-appid="${appid}" data-mode="new" type="button" title="加入「${esc(s.group)}」并写入 Steam（${s.isNewGroup ? '自动新建分组，' : ''}写入前自动备份）">采用并写入</button>`;
  } else if (s && s.group && mode === 'grouped') {
    const keep = (item.currentGroups || []).includes(s.group);
    applyBtn = keep
      ? `<button class="btn btn-sm" data-act="apply" data-appid="${appid}" data-mode="grouped" type="button" title="保留在「${esc(s.group)}」并归档">采用（保留）</button>`
      : `<button class="btn btn-sm btn-primary" data-act="apply" data-appid="${appid}" data-mode="grouped" type="button" title="移到「${esc(s.group)}」并写入 Steam（${s.isNewGroup ? '自动新建分组，' : ''}写入前自动备份）">采用并移动</button>`;
  }
  return `<article class="card${picked ? ' picked' : ''}" data-appid="${appid}" data-mode="${mode}">
    <div class="card-media"><img loading="lazy" src="${esc(item.headerUrl)}" alt="" onerror="this.classList.add('broken')"></div>
    <div class="card-body">
      <div class="card-head">
        <h3 title="${esc(item.name)}">${esc(item.name)}</h3>
        <span class="appid">#${appid}</span>
      </div>
      <div class="card-meta"><span>时长 ${fmtPlaytime(item.playtime)}</span>${familyChip}${cur}${hintChip}</div>
      ${suggBlock}
      <div class="card-actions">
        ${applyBtn}
        <button class="btn btn-sm" data-act="regen" data-appid="${appid}" data-mode="${mode}" type="button">${actionLabel}</button>
        ${ackBtn}
        ${ignoreBtn}
        ${pickBox}
      </div>
    </div>
  </article>`;
}

export function renderList(mode) {
  const items = mode === 'new' ? S.pendingNew : S.pendingGrouped;
  const el = mode === 'new' ? $('#listNew') : $('#listGrouped');

  if (!S.lastScanAt) {
    el.innerHTML = `<div class="empty"><b>还没有扫描过</b>先扫描一次。</div>`;
  } else if (!items.length) {
    el.innerHTML =
      mode === 'new'
        ? `<div class="empty"><b>没有未分组的游戏</b></div>`
        : `<div class="empty"><b>没有待确认的已分组游戏</b></div>`;
  } else {
    el.innerHTML = items.map((it) => cardHtml(it, mode)).join('');
  }

  if (mode === 'grouped') {
    const d = S.stats.groupedDeferred || 0;
    const dn = $('#deferredNote');
    dn.hidden = !d;
    dn.textContent = d
      ? `另有 ${d} 款超出本轮上限，下次扫描继续提示。`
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
  const skipChips = a.skips.map((m) => `<span class="chip" title="${esc(m.reason)}">${esc(m.name)}</span>`).join('');
  const hasPlan = a.moves.length || a.adds.length;
  const planBtn = hasPlan
    ? `<button class="btn btn-sm btn-primary" data-ov="copy-plan" data-group="${esc(g.name)}" type="button">复制调整清单（${a.moves.length + a.adds.length} 条）</button>`
    : '<span class="field-hint">按新预期：组内都保留，无未分组游戏加入。</span>';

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
      <span class="chip${a.addCount ? ' chip-keep' : ''}">未分组加入 ${a.addCount} 款</span>
      <span class="chip">未分组不加入 ${a.skipCount} 款</span>
    </div>
    ${a.moves.length ? `<h4 class="an-h">建议移出「${esc(g.name)}」的游戏（${a.moves.length}）</h4><ul class="an-list">${moveRows}</ul>` : ''}
    ${a.adds.length ? `<h4 class="an-h">建议加入「${esc(g.name)}」的未分组游戏（${a.adds.length}）</h4><ul class="an-list">${addRows}</ul>` : ''}
    ${a.skips.length ? `<h4 class="an-h">不加入本组的未分组游戏（${a.skipCount}）</h4><div class="an-skips">${skipChips}</div>` : ''}
    <div class="an-actions">${planBtn}</div>
  </div>`;
}

function ovGroupHtml(g) {
  const open = ui.openExpect.has(g.name) || (!!g.expectation && !g.analysis);
  const descBlock = g.description
    ? `<p class="ov-desc">${esc(g.description)}</p>
       <p class="engine-note">分类描述 · 来源：${g.descSource === 'llm' ? '大模型' : '标签统计'}${g.descAt ? ' · ' + fmtTime(g.descAt) : ''}${g.descriptionStale ? ' <span class="chip chip-warn">分组成员已变动，描述可能过期</span>' : ''}</p>`
    : `<p class="ov-desc ov-desc-empty">还没有分类描述。</p>`;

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
          <p class="field-hint">已不在库存但仍在收藏里，不参与统计。清理需在 Steam 删除该收藏并重建。</p>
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
      <summary>${g.expectation && g.analysis ? '修改预期 / 重新分析' : '按预期重新分析'}</summary>
      <div class="expect-body">
        <textarea class="expect-input" data-group="${esc(g.name)}" rows="2" placeholder="例如：这个组只收能双人同屏或联机的合作游戏；单人的、纯线上对战的不算。">${esc(expValue)}</textarea>
        <div class="field-row">
          <button class="btn btn-sm btn-primary" data-ov="analyze" data-group="${esc(g.name)}" type="button">${g.analysis ? '按新预期重新分析' : '按预期分析并重新分类'}</button>
          <span class="field-hint">重新判断组内 ${g.count} 款与未分组 ${S.overview.ungroupedCount} 款的归类。</span>
        </div>
      </div>
    </details>
    <div class="ov-games">
      <p class="ov-games-title">组内游戏（${g.count} 款，按游玩时长排序）</p>
      <div class="ov-grid">${gamesHtml}</div>
    </div>
  </section>`;
}

export function renderOverview() {
  const el = $('#overviewList');
  if (!el) return;
  const ov = S.overview;
  if (!S.lastScanAt || !ov) {
    el.innerHTML = `<div class="empty"><b>还没有扫描过</b>扫描后这里会列出各分组。</div>`;
    return;
  }
  if (!ov.groups.length) {
    el.innerHTML = `<div class="empty"><b>还没有自定义分组</b>先在 Steam 里建分组并扫描。</div>`;
    return;
  }
  const topBar = ov.ungrouped.length
    ? `<div class="ov-top"><span>未分组 <b>${ov.ungrouped.length}</b> 款：</span>${ov.ungrouped.map((x) => `<span class="chip"${x.family ? ' title="来自 Steam 家庭共享库"' : ''}>${esc(x.name)}${x.family ? ' <b>家庭库</b>' : ''}</span>`).join('')}</div>`
    : `<div class="ov-top"><span>${ov.totalOwned} 款游戏都已分组。</span></div>`;
  const removedNote = ov.removedTotal
    ? `另有 <b>${ov.removedTotal}</b> 条已移除 / 失效条目（不参与统计）。`
    : '';
  el.innerHTML =
    topBar +
    `<p class="hint ov-total">共 ${ov.groups.length} 个分组，已分组 ${ov.groupedCount} 款游戏。${removedNote}</p>` +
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

export function ovPlanText(g) {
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
    lines.push('', '未分组游戏加入本组：');
    for (const m of a.adds) {
      lines.push(`- ${m.name} (${m.appid}) → 加入「${g.name}」｜${m.reason}`);
    }
  }
  if (!a.moves.length && !a.adds.length) lines.push('', '无需调整：组内都保留，无未分组游戏加入。');
  return lines.join('\n');
}

export function findOverviewGroup(name) {
  return S && S.overview ? S.overview.groups.find((g) => g.name === name) : null;
}

export function renderHistory() {
  const body = $('#historyBody');
  if (!S.history.length) {
    body.innerHTML = '<tr><td colspan="10" style="text-align:center;color:var(--text-2);padding:26px">还没有扫描记录</td></tr>';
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

export function renderIgnored() {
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

/* ---------------- 自动分组（按规则重置并重新分组） ---------------- */
export function renderRegroupRules(force = false) {
  const ta = $('#regroupRules');
  if (!ta) return;
  const saved = (S.config.regroup && S.config.regroup.rules) || '';
  if (ui.rulesDirty && !force) {
    updateRulesStatus();
    return;
  }
  if (ta.value !== saved) ta.value = saved;
  ui.rulesDirty = false;
  updateRulesStatus();
}

export function updateRulesStatus(note = '') {
  const el = $('#rulesStatus');
  if (!el) return;
  const ta = $('#regroupRules');
  const len = ta ? ta.value.trim().length : 0;
  const max = 6000;
  el.classList.remove('err');
  if (note) {
    el.textContent = note;
    if (len > max) el.classList.add('err');
    return;
  }
  if (len > max) {
    el.textContent = `规则过长（${len}/${max} 字），请精简`;
    el.classList.add('err');
  } else if (ui.rulesDirty) {
    el.textContent = `有未保存的修改 · ${len}/${max} 字`;
  } else if (len) {
    el.textContent = `已保存 · ${len}/${max} 字`;
  } else {
    el.textContent = '';
  }
}

function planMemberHtml(m) {
  return `<li class="plan-member">
    <span class="pm-name">${esc(m.name)}</span>
    <span class="appid">#${m.appid}</span>
    <span class="pm-time">${fmtPlaytime(m.playtime)}</span>
    ${m.family ? '<span class="chip chip-family">家庭库</span>' : ''}
    ${m.reason ? `<span class="pm-reason">${esc(m.reason)}</span>` : ''}
  </li>`;
}

function planGroupHtml(g, idx) {
  const members = Array.isArray(g.members) ? g.members : [];
  return `<details class="plan-group" data-plan-group="${idx}">
    <summary>
      <span class="pg-name">${esc(g.name)}</span>
      <span class="chip"><b>${members.length || g.count || 0}</b> 款</span>
    </summary>
    <div class="plan-group-body">
      ${g.description ? `<p class="pg-desc">${esc(g.description)}</p>` : ''}
      <ul class="plan-members">${members.map(planMemberHtml).join('')}</ul>
    </div>
  </details>`;
}

export function renderRegroupPlan() {
  const area = $('#regroupPlanArea');
  if (!area || !S) return;
  const plan = S.regroupPlan;
  if (!plan || !Array.isArray(plan.groups) || !plan.groups.length) {
    const engineNote =
      S.config.engine !== 'llm'
        ? `<div class="banner banner-warn plan-engine-warn">当前建议引擎是「标签规则」；按规则重新分组需要大模型。<button class="btn btn-sm" data-plan="to-settings" type="button">去设置切换</button></div>`
        : '';
    const scanNote =
      !S.lastScanAt || !S.stats.owned
        ? '<p class="field-hint">还没有库存游戏：请先在「设置」填好 Steam 连接并扫描。</p>'
        : '';
    area.innerHTML =
      engineNote +
      `<div class="empty plan-empty"><b>还没有分组方案</b>写下规则后点「生成分组方案」预览。${scanNote ? '<br>' + scanNote : ''}</div>`;
    return;
  }

  const st = plan.stats || {};
  const created = st.createdGroups || [];
  const reused = st.reusedGroups || [];
  const deleted = st.deletedGroups || [];
  const extra = st.extraGroups || [];
  const warnings = plan.warnings || [];
  const statsHtml = [
    `<span class="chip">共 <b>${st.totalGames ?? 0}</b> 款 · <b>${st.groupCount ?? plan.groups.length}</b> 组</span>`,
    reused.length
      ? `<span class="chip chip-keep" title="${esc(reused.join('、'))}">沿用旧组名 ${reused.length} 个</span>`
      : '',
    created.length
      ? `<span class="chip chip-new" title="${esc(created.join('、'))}">新建组名 ${created.length} 个</span>`
      : '',
    extra.length
      ? `<span class="chip chip-hint" title="${esc(extra.join('、'))}">补充分组 ${extra.length} 个</span>`
      : '',
    deleted.length
      ? `<span class="chip chip-warn" title="${esc(deleted.join('、'))}">写入后删除旧分组 ${deleted.length} 个</span>`
      : '',
    st.metaMissing
      ? `<span class="chip chip-warn" title="缺少商店资料，主要按游戏名称判断">缺资料 ${st.metaMissing} 款</span>`
      : '',
  ]
    .filter(Boolean)
    .join('');

  const deletedHtml = deleted.length
    ? `<p class="plan-old">写入后会删除的旧分组：${deleted.map((n) => `<span class="chip">${esc(n)}</span>`).join('')}</p>`
    : '';
  const warningsHtml = warnings.length ? `<ul class="plan-warnings">${warnings.map((w) => `<li>${esc(w)}</li>`).join('')}</ul>` : '';

  area.innerHTML = `<div class="plan">
    <p class="plan-meta">按规则生成 · ${fmtTime(plan.createdAt)}${plan.model ? ` · 模型 ${esc(plan.model)}` : ''}</p>
    <div class="plan-stats">${statsHtml}</div>
    ${deletedHtml}
    ${warningsHtml}
    <details class="help plan-rules">
      <summary>本次使用的分组规则</summary>
      <p class="plan-rules-text">${esc(plan.rules || '')}</p>
    </details>
    <div class="plan-tools">
      <button class="btn btn-sm" data-plan="expand" type="button">展开全部</button>
      <button class="btn btn-sm" data-plan="collapse" type="button">收起全部</button>
      <span class="field-hint">点组名可展开成员与归类理由</span>
    </div>
    <div class="plan-groups">${plan.groups.map(planGroupHtml).join('')}</div>
    <div class="plan-actions">
      <button class="btn btn-primary" data-plan="apply" type="button">确认写入 Steam（重置并重新分组）</button>
      <button class="btn" data-plan="regen" type="button">重新生成方案</button>
      <button class="btn btn-danger" data-plan="discard" type="button">放弃方案</button>
      <span class="field-hint">写入前请退出 Steam；会先自动备份。</span>
    </div>
  </div>`;
}

/* ---------------- 写入备份与恢复 / 写入记录 ---------------- */
export function renderBackups() {
  const el = $('#backupList');
  if (!el) return;
  const list = S.backups || [];
  if (!list.length) {
    el.innerHTML = '<p class="field-hint backup-empty">还没有备份。</p>';
    return;
  }
  el.innerHTML =
    `<div class="backup-list">` +
    list
      .map((b, i) => {
        const undoId = b.undoApplyId || '';
        const isRegroup = b.undoApplyKind === 'regroup';
        const undoBtn = undoId
          ? `<button class="btn btn-sm btn-primary" data-undo-apply="${esc(undoId)}" type="button" title="${
              isRegroup
                ? '只撤销这次重置，之后的改动保持不动'
                : '只撤销这次采用，之后的改动保持不动'
            }">${isRegroup ? '只撤销这次重置' : '只撤销这次'}</button>`
          : '';
        return `<div class="backup-row">
        <span class="bk-time">${fmtTime(b.createdAt) || esc(b.id)}</span>
        ${i === 0 ? '<span class="chip chip-new">最近</span>' : ''}
        <span class="bk-reason">${esc(b.reason || '写入前自动备份')}</span>
        <span class="bk-id" title="备份目录 data/backups/${esc(b.id)}">${esc(b.id)}</span>
        <span class="backup-actions">
          ${undoBtn}
          <button class="btn btn-sm" data-backup="${esc(b.id)}" type="button" title="把 Steam 分组整体回退到这份备份（此后的所有改动会一起回退；回退前会再自动备份当前状态）">整体回退</button>
        </span>
      </div>`;
      })
      .join('') +
    `</div>`;
}

export function renderApplies() {
  const el = $('#applyHistory');
  if (!el) return;
  const list = S.applies || [];
  if (!list.length) {
    el.innerHTML =
      '<h4 class="apply-title">最近写入记录</h4><p class="field-hint">还没有写入记录。</p>';
    return;
  }
  el.innerHTML =
    `<h4 class="apply-title">最近写入记录</h4><ul class="apply-list">` +
    list
      .map((a) => {
        const stateChip = a.undone
          ? `<span class="chip" title="已于 ${esc(fmtTime(a.undone.at) || a.undone.at || '')} 撤销">已撤销</span>`
          : '';
        const isRegroup = a.kind === 'regroup';
        const undoBtn = a.canUndo
          ? `<button class="btn btn-sm" data-undo-apply="${esc(a.id)}" type="button" title="${
              isRegroup
                ? '只撤销这一次按规则重置：恢复为写入前的分组，之后的其他改动保持不动'
                : '只撤销这一次采用：把那次写入的游戏移回写入前的分组，之后的改动保持不动'
            }">${isRegroup ? '撤销这次重置' : '撤销这次'}</button>`
          : '';
        return `<li class="apply-row">
        <span class="apply-kind">${esc(APPLY_KINDS[a.kind] || a.kind || '写入')}</span>
        <span class="apply-time">${fmtTime(a.at)}</span>
        <span class="apply-sum">${esc(a.summary || '')}</span>
        ${stateChip}
        ${a.backupId ? `<span class="bk-id" title="写入前的备份">备份 ${esc(a.backupId)}</span>` : ''}
        ${undoBtn}
      </li>`;
      })
      .join('') +
    `</ul>`;
}

/* ---------------- 设置 ---------------- */
export function currentEngine() {
  const el = $('input[name="engine"]:checked');
  return el ? el.value : 'llm';
}

export function updateSettingsDirtyNote() {
  const el = $('#saveState');
  if (el) el.textContent = ui.settingsDirty ? '有未保存的修改' : '';
}

export function toggleEngineAreas() {
  const eng = currentEngine();
  $('#llmArea').hidden = eng !== 'llm';
  $('#rulesArea').hidden = eng !== 'rules';
}

export function detectPreset(baseUrl) {
  const u = String(baseUrl || '').replace(/\/+$/, '');
  for (const [k, p] of Object.entries(PRESETS)) {
    if (p && p.baseUrl.replace(/\/+$/, '') === u) return k;
  }
  return 'custom';
}

export function networkSummaryText(n) {
  if (!n) return '';
  if (n.active) {
    const src =
      n.source === 'system'
        ? '系统代理'
        : n.source === 'config'
          ? '手动指定'
          : String(n.source || '').startsWith('env')
            ? '环境变量'
            : '';
    return `当前生效：${n.proxyUrl}${src ? `（${src}）` : ''}`;
  }
  if (n.error) return `当前未启用代理：${n.error}`;
  if (n.note) return `当前：${n.note}`;
  return '当前生效：直连（未检测到可用的系统代理）';
}

export function fillSettings(force = false) {
  if (!S || (ui.settingsDirty && !force)) return;
  const c = S.config;
  const l = c.llm || {};
  $('#steamId64').value = c.steamId64 || '';
  $('#steamApiKey').value = c.steamApiKey || '';
  $('#leveldbUser').value = c.leveldbUser || '';
  $('#networkProxy').value = (c.network && c.network.proxy) || '';
  $('#networkInfo').textContent = networkSummaryText(S.network);

  const hint = $('#detectedHint');
  if (S.detectedSteamId) {
    hint.hidden = false;
    hint.innerHTML = `检测到本机最近登录的 SteamID64：<b>${esc(S.detectedSteamId)}</b> <button type="button" class="btn btn-sm" id="btnUseDetected">填入</button>`;
  } else {
    hint.hidden = false;
    hint.textContent = S.lastScanAt ? '' : '未检测到 SteamID64，请手动填写。';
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
  updateSettingsDirtyNote();
}

export function settingsPayload() {
  const val = (id) => $(id).value.trim();
  return {
    steamId64: val('#steamId64'),
    steamApiKey: val('#steamApiKey'),
    leveldbUser: val('#leveldbUser'),
    familyToken: val('#familyToken'),
    network: { proxy: val('#networkProxy') },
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

/* ---------------- 标签页 ---------------- */
export function showTab(name) {
  if (!S) return;
  ui.tab = name;
  $$('.tab').forEach((t) => t.classList.toggle('active', t.dataset.tab === name));
  for (const t of ['pending', 'overview', 'auto', 'history', 'settings']) {
    const p = $(`#panel-${t}`);
    if (p) p.hidden = t !== name;
  }
  if (name === 'settings') fillSettings(false);
  if (name === 'auto') {
    renderRegroupRules(false);
    renderRegroupPlan();
    renderBackups();
    renderApplies();
  }
}
