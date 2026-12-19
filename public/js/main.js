/* 事件绑定与初始化（入口模块） */
import { $, $$, S, setS, ui, api, toast, PRESETS } from './core.js';
import { renderAll, showTab, updateRulesStatus, updateSettingsDirtyNote, toggleEngineAreas, updatePickedButtons } from './view.js';
import {
  refreshSteamPill,
  closeSteamModal,
  doScan,
  cancelCurrentJob,
  startOverviewJob,
  handleOverviewAction,
  regen,
  ackItem,
  ignoreItem,
  unignoreItem,
  applyItems,
  applyAll,
  applyPicked,
  archiveAllKeeps,
  saveRules,
  generateRegroupPlan,
  applyPlan,
  discardPlan,
  undoApply,
  restoreBackup,
  saveSettings,
  testSteam,
  testFamily,
  testLlm,
  restorePrompts,
  exportSettings,
  importSettingsFile,
  quitApp,
  doReset,
  exampleRules,
  readGroupInput,
} from './actions.js';

/* ---------------- 事件绑定 ---------------- */
function bindEvents() {
  $('#btnScan').addEventListener('click', () => doScan(false));
  $('#btnForceScan').addEventListener('click', () => {
    if (confirm('重新扫描并强制重新生成所有待处理游戏的建议？\n\n会再次调用大模型（或商店接口），可能产生费用。')) doScan(true);
  });
  $('#btnCancelJob').addEventListener('click', cancelCurrentJob);
  $('#bannerSettings').addEventListener('click', () => showTab('settings'));

  $$('.tab').forEach((t) => t.addEventListener('click', () => showTab(t.dataset.tab)));
  // 顶部统计卡：点击跳到对应页面（新游戏 / 首次审视都会跳到「待处理」并定位到对应分区）
  $$('.stat[data-jump]').forEach((el) =>
    el.addEventListener('click', () => {
      const j = el.dataset.jump;
      if (j === 'pending-new' || j === 'pending-grouped') {
        showTab('pending');
        const sec = $(j === 'pending-new' ? '#secNew' : '#secGrouped');
        if (sec && typeof sec.scrollIntoView === 'function') sec.scrollIntoView({ behavior: 'smooth', block: 'start' });
      } else {
        showTab(j);
      }
    }),
  );

  // 总览 / 卡片 / 方案 / 备份 / 写入记录上的各类按钮（统一委托）
  document.addEventListener('click', (e) => {
    const ov = e.target.closest('[data-ov]');
    if (ov) {
      handleOverviewAction(ov);
      return;
    }
    const planBtn = e.target.closest('[data-plan]');
    if (planBtn) {
      const act = planBtn.dataset.plan;
      if (act === 'apply') applyPlan(planBtn);
      else if (act === 'regen') generateRegroupPlan();
      else if (act === 'discard') discardPlan(planBtn);
      else if (act === 'to-settings') showTab('settings');
      else if (act === 'expand' || act === 'collapse') {
        const open = act === 'expand';
        $$('.plan-group', $('#regroupPlanArea')).forEach((d) => {
          d.open = open;
        });
      }
      return;
    }
    const undoBtn = e.target.closest('[data-undo-apply]');
    if (undoBtn) {
      undoApply(undoBtn.dataset.undoApply, undoBtn);
      return;
    }
    const backupBtn = e.target.closest('[data-backup]');
    if (backupBtn) {
      restoreBackup(backupBtn.dataset.backup, backupBtn);
      return;
    }
    const act = e.target.closest('[data-act]');
    if (!act) return;
    const appid = Number(act.dataset.appid);
    const mode = act.dataset.mode;
    const kind = act.dataset.act;
    if (kind === 'apply') {
      const it = [...S.pendingNew, ...S.pendingGrouped].find((x) => x.appid === appid);
      const fallback = (it && it.suggestion && it.suggestion.group) || '';
      const gv = readGroupInput(appid, fallback);
      if (!gv.ok) {
        toast('建议分组不能为空，请填写分组名后再采用', true);
        if (gv.el) gv.el.focus();
        return;
      }
      const body = { appids: [appid] };
      if (it && it.suggestion && gv.value !== fallback) body.overrides = { [String(appid)]: gv.value };
      applyItems(body, act);
    }
    if (kind === 'regen') regen(appid, mode, act);
    if (kind === 'ack') ackItem(appid);
    if (kind === 'ignore') {
      const it = [...S.pendingNew, ...S.pendingGrouped].find((x) => x.appid === appid);
      ignoreItem(appid, it ? it.name : '');
    }
    if (kind === 'unignore') unignoreItem(appid, act.dataset.name || '');
  });

  $('#btnApplyAllNew').addEventListener('click', (e) => applyAll('new', e.currentTarget));
  $('#btnApplyAllGrouped').addEventListener('click', (e) => applyAll('grouped', e.currentTarget));
  $('#btnApplyPickedNew').addEventListener('click', (e) => applyPicked('new', e.currentTarget));
  $('#btnApplyPickedGrouped').addEventListener('click', (e) => applyPicked('grouped', e.currentTarget));
  $('#btnArchiveAllKeeps').addEventListener('click', (e) => archiveAllKeeps(e.currentTarget));
  $('#btnSaveRules').addEventListener('click', (e) => saveRules(e.currentTarget));
  $('#btnRegroupPlan').addEventListener('click', () => generateRegroupPlan());
  $('#btnExampleRules').addEventListener('click', () => exampleRules());

  $('#btnDescribeAll').addEventListener('click', () => startOverviewJob('/api/overview/describe', {}, $('#btnDescribeAll')));

  document.addEventListener('input', (e) => {
    const t = e.target;
    if (t.classList && t.classList.contains('group-input')) {
      const changed = String(t.value || '').replace(/\s+/g, ' ').trim() !== String(t.dataset.orig || '').trim();
      t.classList.toggle('edited', changed);
    }
    if (t.classList && t.classList.contains('expect-input')) {
      ui.expectDrafts.set(t.dataset.group, t.value);
    }
    if (t.id === 'regroupRules') {
      ui.rulesDirty = true;
      updateRulesStatus();
    }
    if (t.closest && t.closest('#panel-settings')) {
      ui.settingsDirty = true;
      updateSettingsDirtyNote();
    }
  });
  document.addEventListener('change', (e) => {
    const t = e.target;
    if (t.classList && t.classList.contains('pick')) {
      const key = (t.dataset.mode || '') + ':' + Number(t.dataset.appid);
      if (t.checked) ui.picked.add(key);
      else ui.picked.delete(key);
      const card = t.closest('.card');
      if (card) card.classList.toggle('picked', t.checked);
      updatePickedButtons();
      return;
    }
    if (t.closest && t.closest('#panel-settings')) {
      ui.settingsDirty = true;
      updateSettingsDirtyNote();
    }
    if (t.name === 'engine') toggleEngineAreas();
  });

  // 设置页按钮
  $('#btnSaveTop').addEventListener('click', saveSettings);
  $('#btnTestSteam').addEventListener('click', testSteam);
  $('#btnTestFamily').addEventListener('click', testFamily);
  $('#btnTestLlm').addEventListener('click', testLlm);
  $('#btnRestorePrompts').addEventListener('click', restorePrompts);
  $('#btnExportSettings').addEventListener('click', exportSettings);
  $('#btnImportSettings').addEventListener('click', () => $('#importFile').click());
  $('#importFile').addEventListener('change', async (e) => {
    const file = e.target.files && e.target.files[0];
    e.target.value = '';
    await importSettingsFile(file);
  });
  $('#llmPreset').addEventListener('change', () => {
    const p = PRESETS[$('#llmPreset').value];
    if (p) {
      $('#llmBaseUrl').value = p.baseUrl;
      $('#llmModel').value = p.model;
    }
    ui.settingsDirty = true;
    updateSettingsDirtyNote();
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
      updateSettingsDirtyNote();
      toast('已填入检测到的 SteamID64');
    }
  });

  // Steam 退出提示弹窗
  $('#btnRecheck').addEventListener('click', refreshSteamPill);
  $('#btnCloseModal').addEventListener('click', closeSteamModal);

  // 设置页有未保存修改时，刷新 / 关页前提示
  window.addEventListener('beforeunload', (e) => {
    if (!ui.settingsDirty) return;
    e.preventDefault();
    e.returnValue = '';
  });

  // ESC 关闭弹窗
  document.addEventListener('keydown', (e) => {
    if (e.key === 'Escape' && ui.modalWanted) closeSteamModal();
  });
}

async function init() {
  bindEvents();
  try {
    setS(await api('/api/state'));
    renderAll();
  } catch (e) {
    toast('读取状态失败：' + e.message, true);
  }
  refreshSteamPill();
  setInterval(refreshSteamPill, 4000);
}

init();
