/* 所有用户操作：扫描 / 任务轮询与取消 / 采用 / 撤销 / 重置 / 设置保存与导入导出 */
import {
  $,
  S,
  setS,
  ui,
  api,
  toast,
  copyText,
  fmtTime,
  setPill,
  sleep,
  EXAMPLE_RULES,
} from './core.js';
import {
  renderAll,
  showTab,
  fillSettings,
  refreshState,
  updateRulesStatus,
  updatePickedButtons,
  findOverviewGroup,
  ovPlanText,
  settingsPayload,
  networkSummaryText,
  updateSettingsDirtyNote,
} from './view.js';

/* ---------------- Steam 状态与扫描弹窗 ---------------- */
export async function refreshSteamPill() {
  if (ui.quitting) return;
  try {
    const r = await fetch('/api/steam-status').then((x) => x.json());
    if (ui.quitting) return;
    setPill(r.running);
    if (ui.modalWanted) handleModalSteam(r.running);
  } catch {
    const p = $('#steamPill');
    if (!p) return;
    p.className = 'pill pill-idle';
    p.textContent = '本地服务未响应';
  }
}

export function openSteamModal() {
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

export function closeSteamModal() {
  ui.modalWanted = false;
  $('#steamModal').hidden = true;
}

/* ---------------- 扫描与后台任务 ---------------- */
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

function showCancelJob(show) {
  const btn = $('#btnCancelJob');
  if (!btn) return;
  btn.hidden = !show;
  btn.disabled = false;
  btn.textContent = '取消任务';
}

export async function doScan(force = false) {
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

/** 取消当前后台任务（中止大模型请求，并在下一个检查点停止） */
export async function cancelCurrentJob() {
  const cur = ui.currentJob;
  const btn = $('#btnCancelJob');
  if (!cur) return;
  if (btn) {
    btn.disabled = true;
    btn.textContent = '正在取消…';
  }
  try {
    await api('/api/job/cancel', { jobId: cur.id });
    // 轮询循环会在任务结束（cancelled）后收尾
  } catch (e) {
    if (btn && btn.isConnected) {
      btn.disabled = false;
      btn.textContent = '取消任务';
    }
    toast(e.message, true);
  }
}

/** 轮询后台任务（扫描 / 分组总览 / 自动分组），结束时返回 true；失败或取消返回 false */
async function pollJob(id, kind = 'scan') {
  ui.currentJob = { id, kind };
  showCancelJob(true);
  let fails = 0;
  while (ui.polling) {
    await sleep(650);
    if (!ui.polling) break;
    let res;
    try {
      res = await api('/api/job?id=' + encodeURIComponent(id));
      fails = 0;
    } catch (e) {
      // 任务不存在 / 已过期（通常是服务重启或任务已被清理）：停止轮询，避免空转
      if (e.status === 404 || ++fails >= 5) {
        ui.polling = false;
        ui.currentJob = null;
        showCancelJob(false);
        setScanUI(false);
        toast(e.status === 404 ? '任务已结束或服务已重启，请重新发起任务' : e.message, true);
        await refreshState();
        return false;
      }
      continue;
    }
    const job = res && res.job;
    if (!job) continue;
    setScanUI(true, job.message || '处理中…', job.pct || 0);
    if (!job.done) continue;

    ui.polling = false;
    ui.currentJob = null;
    showCancelJob(false);
    if (job.error) {
      setScanUI(false);
      if (job.cancelled || job.code === 'CANCELLED') {
        toast('任务已取消');
        await refreshState();
        return false;
      }
      if (kind === 'scan' && job.code === 'STEAM_RUNNING') {
        openSteamModal();
      } else {
        toast(job.error, true);
        if (kind === 'scan' && ['NEED_STEAM_ID', 'NEED_STEAM_KEY', 'NEED_LLM'].includes(job.code)) showTab('settings');
        if (kind === 'regroup' && ['NEED_STEAM_ID', 'NEED_LLM'].includes(job.code)) showTab('settings');
      }
      return false;
    }
    if (job.state) {
      setS(job.state);
      if (kind === 'scan') ui.expectDrafts.clear();
      ui.picked.clear();
      renderAll();
    }
    setScanUI(false);
    if (kind === 'scan' && S) {
      toast(`扫描完成：${S.stats.newCount} 款未分组，${S.stats.groupedPending} 款已分组待确认`);
      if (S.stats.newCount + S.stats.groupedPending > 0) showTab('pending');
    } else {
      toast(job.message || '完成');
    }
    return true;
  }
  ui.currentJob = null;
  showCancelJob(false);
  return false;
}

export async function startOverviewJob(path, body, btn) {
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

/* ---------------- 分组总览操作 ---------------- */
export function handleOverviewAction(btn) {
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

/* ---------------- 建议卡片上的单条操作 ---------------- */
export async function regen(appid, mode, btn) {
  const oldLabel = btn.textContent;
  btn.disabled = true;
  btn.textContent = '生成中…';
  try {
    const r = await api('/api/resuggest', { appid });
    if (r.state) {
      setS(r.state);
      renderAll();
    }
    toast('已重新生成建议');
  } catch (e) {
    toast(e.message, true);
    btn.disabled = false;
    btn.textContent = oldLabel;
  }
}

export async function ackItem(appid) {
  try {
    const r = await api('/api/ack', { appid });
    if (r.state) {
      setS(r.state);
      renderAll();
    }
    toast('已归档，不再出现在「待确认」里');
  } catch (e) {
    toast(e.message, true);
  }
}

export async function ignoreItem(appid, name) {
  try {
    const r = await api('/api/ignore', { appid });
    if (r.state) {
      setS(r.state);
      renderAll();
    }
    toast(`已忽略《${name || appid}》，之后不再为它生成建议（可在 设置 → 已忽略的游戏 里取消忽略）`);
  } catch (e) {
    toast(e.message, true);
  }
}

export async function unignoreItem(appid, name) {
  try {
    const r = await api('/api/unignore', { appid });
    if (r.state) {
      setS(r.state);
      renderAll();
    }
    toast(`已取消忽略《${name || appid}》，下次扫描会重新给出建议`);
  } catch (e) {
    toast(e.message, true);
  }
}

/* ---------------- 采用建议并写入 Steam ---------------- */
export function readGroupInput(appid, fallback) {
  const el = document.getElementById(`grp-${appid}`);
  if (!el) return { ok: true, value: String(fallback || ''), el: null };
  const value = String(el.value || '')
    .replace(/\s+/g, ' ')
    .trim();
  return { ok: !!value, value, el };
}

export async function applyItems(body, btn) {
  if (ui.polling) {
    toast('有任务正在进行，请等它完成后再采用建议');
    return;
  }
  const oldLabel = btn ? btn.textContent : '';
  if (btn) {
    btn.disabled = true;
    btn.textContent = '写入中…';
  }
  try {
    const r = await api('/api/apply/suggestions', body);
    if (r.state) {
      setS(r.state);
      ui.picked.clear();
      renderAll();
    }
    toast(r.message || '已采用并写入 Steam');
  } catch (e) {
    toast(e.message, true);
    if (e.code === 'STALE_PLAN' || e.code === 'NOT_PENDING' || e.code === 'NO_SUGGESTION' || e.code === 'BAD_GROUP_NAME')
      await refreshState();
  } finally {
    // 「全部采用并写入 / 全部采用建议 / 采用所选」是固定按钮，不在列表重绘范围内，无论成败都要恢复可点
    if (btn && btn.isConnected) {
      btn.disabled = false;
      btn.textContent = oldLabel;
      updatePickedButtons();
    }
  }
}

export async function applyAll(scope, btn) {
  if (!S) return;
  if (ui.polling) {
    toast('有任务正在进行，请等它完成后再采用建议');
    return;
  }
  const items = scope === 'new' ? S.pendingNew : S.pendingGrouped;
  const label = scope === 'new' ? '未分组' : '已分组 · 待确认';
  if (!items.length) {
    toast(`「${label}」里没有待处理的游戏`);
    return;
  }
  const ready = items.filter((it) => it.suggestion && it.suggestion.group);
  if (!ready.length) {
    toast(`「${label}」里还没有可采用的建议，请先点右上角「扫描并生成建议」`);
    return;
  }
  // 卡片上的建议分组可能被手动改过；只把与已存建议不同的作为 overrides 发给后端
  const overrides = {};
  for (const it of ready) {
    const gv = readGroupInput(it.appid, it.suggestion.group);
    if (!gv.ok) {
      toast(`《${it.name}》的建议分组不能为空，请填写后再采用`, true);
      if (gv.el) gv.el.focus();
      return;
    }
    if (gv.value !== it.suggestion.group) overrides[String(it.appid)] = gv.value;
  }
  const targetOf = (it) => overrides[String(it.appid)] || it.suggestion.group;
  const known = new Set(S.allGroupNames || []);
  const newNames = [...new Set(ready.map(targetOf).filter((g) => !known.has(g)))];
  const newLine = newNames.length ? `会自动新建分组：${newNames.join('、')}\n` : '';
  let ok;
  if (scope === 'new') {
    ok = confirm(
      `确认把「未分组」里 ${ready.length} 条已有建议写入 Steam？\n\n` +
        `${newLine}` +
        `写入前会自动备份原分组；请先完全退出 Steam。\n还没有生成建议的游戏会留在列表里。`,
    );
  } else {
    const moves = ready.filter((it) => !(it.currentGroups || []).includes(targetOf(it))).length;
    const keeps = ready.length - moves;
    ok = confirm(
      `确认采用「已分组 · 待确认」里 ${ready.length} 条已有建议？\n\n` +
        `• ${moves} 款会换组并写入 Steam${newNames.length ? `（新建分组：${newNames.join('、')}）` : ''}\n` +
        `• ${keeps} 款保留当前分组：只归档，不改 Steam\n` +
        `写入前会自动备份原分组；请先完全退出 Steam。`,
    );
  }
  if (!ok) return;
  const body = { scope };
  if (Object.keys(overrides).length) body.overrides = overrides;
  await applyItems(body, btn);
}

/** 只采用当前块里勾选的若干条（卡片左下角勾选） */
export async function applyPicked(mode, btn) {
  if (!S) return;
  if (ui.polling) {
    toast('有任务正在进行，请等它完成后再采用建议');
    return;
  }
  const items = mode === 'new' ? S.pendingNew : S.pendingGrouped;
  const label = mode === 'new' ? '未分组' : '已分组 · 待确认';
  const picked = items.filter((it) => ui.picked.has(mode + ':' + it.appid));
  if (!picked.length) {
    toast(`先在「${label}」里勾选要采用的游戏`);
    return;
  }
  const ready = picked.filter((it) => it.suggestion && it.suggestion.group);
  if (!ready.length) {
    toast('所选游戏还没有可采用的建议，请先取消勾选或点「生成建议」');
    return;
  }
  const overrides = {};
  for (const it of ready) {
    const gv = readGroupInput(it.appid, it.suggestion.group);
    if (!gv.ok) {
      toast(`《${it.name}》的建议分组不能为空，请填写后再采用`, true);
      if (gv.el) gv.el.focus();
      return;
    }
    if (gv.value !== it.suggestion.group) overrides[String(it.appid)] = gv.value;
  }
  const targetOf = (it) => overrides[String(it.appid)] || it.suggestion.group;
  const known = new Set(S.allGroupNames || []);
  const newNames = [...new Set(ready.map(targetOf).filter((g) => !known.has(g)))];
  const skipped = picked.length - ready.length;
  let detail = '';
  if (mode === 'new') {
    detail = `• ${ready.length} 款未分组游戏加入建议分组并写入 Steam\n`;
  } else {
    const moves = ready.filter((it) => !(it.currentGroups || []).includes(targetOf(it))).length;
    detail =
      `• ${moves} 款换组并写入 Steam\n` + `• ${ready.length - moves} 款保留当前分组：只归档，不改 Steam\n`;
  }
  const ok = confirm(
    `采用所选 ${ready.length} 条建议？\n\n` +
      detail +
      (newNames.length ? `• 会自动新建分组：${newNames.join('、')}\n` : '') +
      (skipped ? `• 另勾选 ${skipped} 款还没生成建议，本次跳过、仍留在列表里\n` : '') +
      `写入前会自动备份原分组；请先完全退出 Steam。`,
  );
  if (!ok) return;
  const body = { appids: ready.map((it) => it.appid) };
  if (Object.keys(overrides).length) body.overrides = overrides;
  await applyItems(body, btn);
}

export async function archiveAllKeeps(btn) {
  if (!S) return;
  if (ui.polling) {
    toast('有任务正在进行，请等它完成后再归档');
    return;
  }
  const keeps = S.pendingGrouped.filter(
    (it) => it.suggestion && it.suggestion.group && (it.currentGroups || []).includes(it.suggestion.group),
  );
  if (!keeps.length) {
    toast('「已分组 · 待确认」里没有建议「保留当前分组」的游戏');
    return;
  }
  const ok = confirm(
    `只归档 ${keeps.length} 条「保留当前分组」建议？\n\n` +
      `• 只归档这些建议，不改 Steam，也不处理建议换组 / 新分组的游戏\n` +
      `• 归档后这些游戏不再出现在「待确认」里\n` +
      `• 之后可在「记录与备份」页只撤销这次归档`,
  );
  if (!ok) return;
  await applyItems({ scope: 'grouped-keeps' }, btn);
}

/* ---------------- 自动分组（按规则重置并重新分组） ---------------- */
export async function saveRules(btn) {
  const ta = $('#regroupRules');
  const rules = ta ? ta.value : '';
  const oldLabel = btn ? btn.textContent : '';
  if (btn) {
    btn.disabled = true;
    btn.textContent = '保存中…';
  }
  try {
    const r = await api('/api/regroup/rules', { rules });
    if (r.state) {
      setS(r.state);
      ui.rulesDirty = false;
      renderAll();
    }
    updateRulesStatus('规则已保存');
    toast('分组规则已保存');
  } catch (e) {
    toast(e.message, true);
    updateRulesStatus(e.message);
  } finally {
    if (btn && btn.isConnected) {
      btn.disabled = false;
      btn.textContent = oldLabel;
    }
  }
}

export async function generateRegroupPlan() {
  const ta = $('#regroupRules');
  if (!ta) return;
  const rules = ta.value.trim();
  if (!rules) {
    toast('请先写下你的分组规则，再生成方案', true);
    ta.focus();
    return;
  }
  if (ui.polling) {
    toast('有任务正在进行，请等它完成');
    return;
  }
  const btn = $('#btnRegroupPlan');
  const oldLabel = btn ? btn.textContent : '';
  if (btn) {
    btn.disabled = true;
    btn.textContent = '生成中…';
  }
  try {
    const r = await api('/api/regroup/plan', { rules });
    ui.polling = true;
    setScanUI(true, '准备中…', 1);
    const ok = await pollJob(r.jobId, 'regroup');
    if (ok) {
      ui.rulesDirty = false;
      updateRulesStatus();
    }
  } catch (e) {
    setScanUI(false);
    toast(e.message, true);
    if (e.code === 'NEED_STEAM_ID' || e.code === 'NEED_LLM') showTab('settings');
  } finally {
    if (btn && btn.isConnected) {
      btn.disabled = false;
      btn.textContent = oldLabel;
    }
  }
}

export async function applyPlan(btn) {
  if (!S || !S.regroupPlan) return;
  if (ui.polling) {
    toast('有任务正在进行，请等它完成后再写入');
    return;
  }
  const p = S.regroupPlan;
  const st = p.stats || {};
  const created = st.createdGroups || [];
  const deleted = st.deletedGroups || [];
  const preserve = (S.config.ignoreCollections || []).join('、') || '收藏夹、已隐藏';
  const ok = confirm(
    `确认按这个方案重置并写入 Steam？\n\n` +
      `• 写入 ${st.groupCount ?? p.groups.length} 个分组，共 ${st.totalGames ?? '全部'} 款游戏\n` +
      (created.length ? `• 新建 ${created.length} 个分组：${created.join('、')}\n` : '') +
      (deleted.length ? `• 删除 ${deleted.length} 个旧分组：${deleted.join('、')}\n` : '') +
      `• 忽略名单里的分组（${preserve}）保持不变\n` +
      `• 请先完全退出 Steam；写入前会自动备份当前分组，可在「记录与备份」页恢复`,
  );
  if (!ok) return;
  const oldLabel = btn ? btn.textContent : '';
  if (btn) {
    btn.disabled = true;
    btn.textContent = '写入中…';
  }
  try {
    const r = await api('/api/regroup/apply', { planId: p.id });
    if (r.state) {
      setS(r.state);
      renderAll();
    }
    toast(r.message || '已按方案写入 Steam');
  } catch (e) {
    toast(e.message, true);
    if (['STALE_PLAN', 'NO_PLAN', 'NEED_STEAM_ID'].includes(e.code)) await refreshState();
  } finally {
    if (btn && btn.isConnected) {
      btn.disabled = false;
      btn.textContent = oldLabel;
    }
  }
}

export async function discardPlan(btn) {
  if (!confirm('放弃当前分组方案？\n\n不会改动 Steam，只会删除这份预览方案。')) return;
  const oldLabel = btn ? btn.textContent : '';
  if (btn) {
    btn.disabled = true;
    btn.textContent = '处理中…';
  }
  try {
    const r = await api('/api/regroup/discard', {});
    if (r.state) {
      setS(r.state);
      renderAll();
    }
    toast(r.message || '已放弃当前方案');
  } catch (e) {
    toast(e.message, true);
  } finally {
    if (btn && btn.isConnected) {
      btn.disabled = false;
      btn.textContent = oldLabel;
    }
  }
}

/* ---------------- 撤销单次写入 / 整体回退备份 ---------------- */
export async function undoApply(applyId, btn) {
  if (ui.polling) {
    toast('有任务正在进行，请等它完成后再撤销');
    return;
  }
  const a = (S.applies || []).find((x) => x.id === applyId);
  const isRegroup = !!(a && a.kind === 'regroup');
  const when = a ? fmtTime(a.at) : '';
  const what = a && a.summary ? `（${a.summary}）` : '';
  const ok = confirm(
    isRegroup
      ? `只撤销这一次「按规则重置」？\n\n` +
          `撤销${when ? ` ${when} ` : '这次'}的按规则重置${what}：\n` +
          `• 分组恢复为这次重置写入前的状态；之后的其他采用 / 撤销 / 恢复如已发生则不能只撤销这一次\n` +
          `• 重置前的建议、待确认记录与分类描述记录一并还原，可重新决定\n` +
          `• 请先完全退出 Steam；撤销前会自动备份当前分组`
      : `只撤销这一次采用？\n\n` +
          `撤销${when ? ` ${when} ` : '这次'}的采用写入${what}：\n` +
          `• 只把这次写入的游戏移回写入前的分组；之后的其他采用 / 撤销保持不动\n` +
          `• 这次对应的建议会回到待办，可重新决定\n` +
          `• 如果同一款游戏之后又被改过组，那一款会跳过\n` +
          `• 请先完全退出 Steam；撤销前会自动备份当前分组`,
  );
  if (!ok) return;
  const oldLabel = btn ? btn.textContent : '';
  if (btn) {
    btn.disabled = true;
    btn.textContent = '撤销中…';
  }
  try {
    const r = await api('/api/applies/undo', { applyId });
    if (r.state) {
      setS(r.state);
      renderAll();
    }
    toast(r.message || (isRegroup ? '已撤销这次按规则重置' : '已撤销这次采用'));
  } catch (e) {
    toast(e.message, true);
    if (['STEAM_RUNNING', 'NOT_FOUND', 'ALREADY_UNDONE', 'NOT_UNDOABLE'].includes(e.code)) await refreshState();
  } finally {
    if (btn && btn.isConnected) {
      btn.disabled = false;
      btn.textContent = oldLabel;
    }
  }
}

export async function restoreBackup(backupId, btn) {
  if (ui.polling) {
    toast('有任务正在进行，请等它完成后再回退备份');
    return;
  }
  const b = (S.backups || []).find((x) => x.id === backupId);
  const when = b ? fmtTime(b.createdAt) : backupId;
  const ok = confirm(
    `整体回退到这份备份？\n\n` +
      `将把 Steam 里的自定义分组整体恢复为 ${when} 的版本${b && b.reason ? `（${b.reason}）` : ''}。\n` +
      `• 会把这份备份之后的所有改动（包括之后的其他采用、撤销、重置）一起回退\n` +
      `• 若只想撤回某一次「采用建议」或「按规则重置」，请点那条备份的「只撤销这次」\n` +
      `• 当前分组会先自动备份，之后还可以再回退回来\n` +
      `• 请先完全退出 Steam\n` +
      `• 只恢复 Steam 分组；本地扫描建议会按回退后的分组重置`,
  );
  if (!ok) return;
  const oldLabel = btn ? btn.textContent : '';
  if (btn) {
    btn.disabled = true;
    btn.textContent = '回退中…';
  }
  try {
    const r = await api('/api/backups/restore', { backupId });
    if (r.state) {
      setS(r.state);
      renderAll();
    }
    toast(r.message || '已从备份恢复');
  } catch (e) {
    toast(e.message, true);
    if (['STALE_PLAN', 'BAD_BACKUP', 'NEED_STEAM_ID'].includes(e.code)) await refreshState();
  } finally {
    if (btn && btn.isConnected) {
      btn.disabled = false;
      btn.textContent = oldLabel;
    }
  }
}

/* ---------------- 设置保存 / 测试 / 导入导出 / 重置 ---------------- */
export async function saveSettings() {
  const btn = $('#btnSaveTop');
  const oldLabel = btn ? btn.textContent : '';
  if (btn) {
    btn.disabled = true;
    btn.textContent = '保存中…';
  }
  try {
    const body = settingsPayload();
    const r = await api('/api/settings', body);
    setS(r.state);
    ui.settingsDirty = false;
    renderAll();
    fillSettings(true);
    toast('设置已保存');
  } catch (e) {
    toast(e.message, true);
  } finally {
    if (btn && btn.isConnected) {
      btn.disabled = false;
      btn.textContent = oldLabel;
    }
  }
}

export async function testSteam() {
  const el = $('#steamTestResult');
  el.className = 'test-result';
  el.textContent = '测试中…';
  try {
    const r = await api('/api/test/steam', {
      steamApiKey: $('#steamApiKey').value.trim(),
      steamId64: $('#steamId64').value.trim(),
      network: { proxy: $('#networkProxy').value.trim() },
    });
    if (r.network) $('#networkInfo').textContent = networkSummaryText(r.network);
    el.textContent = r.ok ? r.message : '失败：' + r.error;
    el.className = 'test-result ' + (r.ok ? 'ok' : 'err');
  } catch (e) {
    el.textContent = '失败：' + e.message;
    el.className = 'test-result err';
  }
}

export async function testFamily() {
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

export async function testLlm() {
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

export async function restorePrompts() {
  try {
    const d = await api('/api/defaults');
    $('#llmSystemPrompt').value = d.systemPrompt;
    $('#llmUserTemplate').value = d.userPromptTemplate;
    ui.settingsDirty = true;
    updateSettingsDirtyNote();
    toast('已恢复默认提示词，记得点「保存设置」');
  } catch (e) {
    toast(e.message, true);
  }
}

export async function exportSettings() {
  try {
    const data = await api('/api/settings/export');
    const text = JSON.stringify(data, null, 2);
    const blob = new Blob([text], { type: 'application/json' });
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    a.download = 'steam-grouper-settings.json';
    document.body.appendChild(a);
    a.click();
    a.remove();
    setTimeout(() => URL.revokeObjectURL(url), 2000);
    toast('设置已导出（不含密钥、SteamID64 等个人信息）');
  } catch (e) {
    toast(e.message, true);
  }
}

export async function importSettingsFile(file) {
  if (!file) return;
  let payload;
  try {
    payload = JSON.parse(await file.text());
  } catch {
    toast('文件不是有效的 JSON，无法导入', true);
    return;
  }
  const ok = confirm(
    '导入设置？\n\n' +
      '• 会按文件覆盖引擎、模型地址与参数、扫描 / 规则等非密钥设置\n' +
      '• 文件里没有密钥、SteamID64、家庭库令牌（或为空）时，保留当前已填的值\n' +
      '• 不会改动本地 Steam 分组与记录',
  );
  if (!ok) return;
  try {
    const r = await api('/api/settings/import', payload);
    if (r.state) {
      setS(r.state);
      ui.settingsDirty = false;
      renderAll();
      fillSettings(true);
    }
    toast(r.message || '已导入设置');
  } catch (e) {
    toast(e.message, true);
  }
}

export async function quitApp() {
  if (
    !confirm(
      '退出 Steam 分组 AI 助手？\n\n退出后后台服务会停止，本页面不能再操作；下次重新运行程序即可再次打开。',
    )
  )
    return;
  try {
    ui.quitting = true;
    await api('/api/shutdown', {});
    document.body.innerHTML =
      '<div class="bye-card"><h1>Steam 分组 AI 助手已退出</h1><p>后台服务已经停止，可以关闭这个页面了。</p><p>下次重新运行程序即可再次打开；如果页面上有没来得及保存的设置修改，需要重新打开后再改。</p></div>';
  } catch (e) {
    ui.quitting = false;
    toast(e.message, true);
  }
}

export async function doReset(scope) {
  try {
    const r = await api('/api/reset', { scope });
    setS(r.state);
    renderAll();
    toast(scope === 'grouped' ? '已清除「待确认」记录' : '已清空全部建议与历史');
  } catch (e) {
    toast(e.message, true);
  }
}

export async function exampleRules() {
  const ta = $('#regroupRules');
  if (!ta) return;
  if (ta.value.trim() && ta.value.trim() !== EXAMPLE_RULES && !confirm('用示例规则替换当前内容？')) return;
  ta.value = EXAMPLE_RULES;
  ui.rulesDirty = true;
  updateRulesStatus();
  ta.focus();
}

