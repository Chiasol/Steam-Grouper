/* 事件绑定与初始化（入口模块） */
import { $, $$, S, setS, ui, api, toast, PRESETS } from './core.js';
import { renderAll, showTab, updateRulesStatus, updateSettingsDirtyNote, toggleEngineAreas, updatePickedButtons, openGroupMenu, closeGroupMenu } from './view.js';
import {
  refreshSteamPill,
  closeSteamModal,
  doScan,
  cancelCurrentJob,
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
  // 顶部统计卡：点击跳到对应页面（「待处理」卡定位到待处理页顶部）
  $$('.stat[data-jump]').forEach((el) =>
    el.addEventListener('click', () => {
      const j = el.dataset.jump;
      showTab(j);
      if (j === 'pending') {
        const panel = $('#panel-pending');
        if (panel && typeof panel.scrollIntoView === 'function') panel.scrollIntoView({ behavior: 'smooth', block: 'start' });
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
    if (confirm('清除所有「待确认」记录？\n\n之后所有已分组的游戏会在后续扫描中重新被提示一次。')) doReset('grouped');
  });
  $('#btnResetAll').addEventListener('click', () => {
    if (confirm('清空全部建议与历史？\n\n包括未分组游戏已经生成过的建议，下次扫描会重新生成（可能再次调用大模型）。')) doReset('all');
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

  // 建议分组下拉：聚焦或点击时列出当前全部分组（不受输入框内容过滤），可点选或继续手输新组名
  let groupMenuInput = null;
  let groupMenuAt = 0;
  const showGroupMenu = (input) => {
    groupMenuInput = input;
    groupMenuAt = Date.now();
    openGroupMenu(input);
  };
  document.addEventListener('focusin', (e) => {
    if (e.target.classList && e.target.classList.contains('group-input')) showGroupMenu(e.target);
  });
  document.addEventListener('click', (e) => {
    const input = e.target.closest && e.target.closest('.group-input');
    if (input) {
      showGroupMenu(input);
      return;
    }
    if (!e.target.closest || !e.target.closest('#groupMenu')) closeGroupMenu();
  });
  const groupMenu = $('#groupMenu');
  if (groupMenu) {
    // 阻止输入框失焦，点选项时保持焦点在输入框上
    groupMenu.addEventListener('mousedown', (e) => e.preventDefault());
    groupMenu.addEventListener('click', (e) => {
      const btn = e.target.closest('.group-option');
      if (!btn || !groupMenuInput) return;
      groupMenuInput.value = btn.dataset.value || '';
      groupMenuInput.dispatchEvent(new Event('input', { bubbles: true }));
      groupMenuInput.focus();
      closeGroupMenu();
    });
  }
  document.addEventListener('focusout', (e) => {
    if (e.target.classList && e.target.classList.contains('group-input')) {
      const input = e.target;
      setTimeout(() => {
        if (document.activeElement !== input) closeGroupMenu();
      }, 0);
    }
  });
  window.addEventListener('resize', closeGroupMenu);
  document.addEventListener('scroll', (e) => {
    if (e.target && e.target.id === 'groupMenu') return;
    // 聚焦输入框时浏览器可能自动滚动页面，刚打开的下拉不要被这次滚动立刻关掉
    if (Date.now() - groupMenuAt < 200) return;
    closeGroupMenu();
  }, true);

  // 设置页有未保存修改时，刷新 / 关页前提示
  window.addEventListener('beforeunload', (e) => {
    if (!ui.settingsDirty) return;
    e.preventDefault();
    e.returnValue = '';
  });

  // 键盘：ESC 关闭弹窗 / 下拉；上下键选择分组，回车确认
  document.addEventListener('keydown', (e) => {
    if (e.key === 'Escape' && ui.modalWanted) closeSteamModal();
    const t = e.target;
    const isGroupInput = t && t.classList && t.classList.contains('group-input');
    const menu = $('#groupMenu');
    const open = menu && !menu.hidden;
    if (!isGroupInput) {
      if (e.key === 'Escape' && open) closeGroupMenu();
      return;
    }
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      if (!open) {
        showGroupMenu(t);
        return;
      }
      const opts = $('.group-option', menu);
      if (!opts.length) return;
      let idx = opts.findIndex((b) => b.classList.contains('active'));
      idx = e.key === 'ArrowDown' ? (idx + 1) % opts.length : (idx - 1 + opts.length) % opts.length;
      opts.forEach((b, i) => b.classList.toggle('active', i === idx));
      if (opts[idx].scrollIntoView) opts[idx].scrollIntoView({ block: 'nearest' });
    } else if (e.key === 'Enter' && open) {
      const act = menu.querySelector('.group-option.active');
      if (act) {
        e.preventDefault();
        act.click();
      }
    } else if (e.key === 'Escape' && open) {
      e.preventDefault();
      closeGroupMenu();
    }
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
