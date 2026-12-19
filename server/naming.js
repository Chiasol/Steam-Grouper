/**
 * 分组命名规律：从现有分组名归纳语言、大小写、词数、连接符等风格，
 * 用于 1) 给大模型的提示词里写明命名约定；2) 校验大模型给出的新分组名；3) 规则引擎起新组名。
 * 目标：新分组名放进现有分组列表里整齐一致。
 */

const CJK_RE = /[\u3400-\u9fff]/;
const LATIN_RE = /[A-Za-z]/;

const PLACEHOLDER_RE =
  /^(?:新分组|新组|新增分组|其他|其它|其他组|其它组|未分类|未分组|待定|杂项|其他游戏|其它游戏|other|others|misc|miscellaneous|uncategorized|unsorted|new\s*group|group|tbd|to\s*be\s*(?:sorted|classified))$/i;

const SMALL_WORDS = new Set(['a', 'an', 'and', 'as', 'at', 'but', 'by', 'for', 'from', 'in', 'into', 'of', 'on', 'or', 'the', 'to', 'vs', 'with']);

/** 分组名开头的编号前缀：「08 | Co-op Party」「01. 动作」「2 - 策略」「[03] 解谜」 */
const SERIES_PLAIN_RE = /^\s*(\d{1,3})(\s*)([|｜:：.．、\-–—])(\s*)(\S[\s\S]*)$/;
const SERIES_BRACKET_RE = /^\s*([\[【(（])\s*(\d{1,3})\s*([\]】)）])(\s*)(\S[\s\S]*)$/;

/** 拆出分组名开头的编号前缀；没有则返回 null */
export function parseSeriesPrefix(name) {
  const raw = String(name == null ? '' : name).trim();
  let m = raw.match(SERIES_PLAIN_RE);
  if (m) {
    const [, digits, sp1, punct, sp2, rest] = m;
    return {
      kind: 'plain',
      num: Number(digits),
      width: digits.length,
      padded: digits.length > 1 && digits[0] === '0',
      sep: `${sp1}${punct}${sp2}`,
      rest: rest.trim(),
    };
  }
  m = raw.match(SERIES_BRACKET_RE);
  if (m) {
    const [, open, digits, close, space, rest] = m;
    return {
      kind: 'bracket',
      num: Number(digits),
      width: digits.length,
      padded: digits.length > 1 && digits[0] === '0',
      open,
      close,
      space,
      rest: rest.trim(),
    };
  }
  return null;
}

/** 去掉编号前缀后的主题词；没有前缀时返回清理后的原文 */
export function stripSeriesPrefix(name) {
  const sp = parseSeriesPrefix(name);
  return sp ? sp.rest : cleanGroupCore(name);
}

/** 按编号风格把数字格式化为前缀字符串（如 10 + ' | ' → "10 | "） */
export function formatSeriesPrefix(series, num) {
  const numStr = series.padded ? String(num).padStart(series.width || 2, '0') : String(num);
  return series.kind === 'bracket'
    ? `${series.open}${numStr}${series.close}${series.space || ' '}`
    : `${numStr}${series.sep}`;
}

function cleanGroupCore(name) {
  return String(name == null ? '' : name)
    .replace(/^[\s"'“”‘’「」『』]+/, '')
    .replace(/[\s"'“”‘’「」『』]+$/, '')
    .replace(/\s+/g, ' ')
    .trim()
    .slice(0, 40);
}

/** 比较用的分组名键：去掉引号、编号前缀、首尾连接符，合并空白并转小写 */
export function normalizeGroupKey(name) {
  const core = stripSeriesPrefix(name)
    .replace(/^[\s|｜:：.．、\-–—]+/, '')
    .replace(/[\s|｜:：.．、\-–—]+$/, '')
    .replace(/\s+/g, ' ')
    .trim()
    .toLowerCase();
  return core;
}

/**
 * 把模型给的分组名对应到现有分组：先精确匹配，再忽略编号前缀 / 大小写 / 空白做核心词匹配。
 * 命中返回现有分组的完整名称（含编号前缀），否则返回 ''。
 */
export function resolveExistingGroupName(name, existingNames) {
  const raw = String(name == null ? '' : name).trim();
  if (!raw) return '';
  const list = [...new Set((existingNames || []).map((n) => String(n == null ? '' : n).trim()).filter(Boolean))];
  if (!list.length) return '';
  if (list.includes(raw)) return raw;
  const key = normalizeGroupKey(raw);
  if (!key) return '';
  const hits = list.filter((n) => normalizeGroupKey(n) === key);
  if (!hits.length) return '';
  if (hits.length === 1) return hits[0];
  // 多个现有分组核心词相同时，优先无前缀的那个，其次取名字更短的，保证确定性
  return hits.sort((a, b) => Number(!!parseSeriesPrefix(a)) - Number(!!parseSeriesPrefix(b)) || a.length - b.length || a.localeCompare(b))[0];
}

/**
 * 归纳一组现有分组名里的编号前缀约定（达到 60% 才视为约定）。
 * restartNumber=true 时 next 从 1 开始（整套重置分组用），否则从现有最大编号 +1 开始。
 */
function detectSeriesStyle(names) {
  const list = (names || []).map((n) => String(n == null ? '' : n).trim()).filter(Boolean);
  if (!list.length) return null;
  const hits = [];
  for (const n of list) {
    const sp = parseSeriesPrefix(n);
    if (sp) hits.push(sp);
  }
  if (!hits.length || hits.length / list.length < 0.6) return null;
  const byShape = new Map();
  for (const h of hits) {
    const key = h.kind === 'bracket' ? `b:${h.open}${h.close}` : `p:${h.sep}`;
    if (!byShape.has(key)) byShape.set(key, []);
    byShape.get(key).push(h);
  }
  const [, used] = [...byShape.entries()].sort((a, b) => b[1].length - a[1].length)[0];
  const sample = used[0];
  const paddedList = used.filter((h) => h.padded);
  const padded = paddedList.length >= used.length / 2;
  const width = padded ? Math.max(...paddedList.map((h) => h.width)) : 0;
  const max = Math.max(...used.map((h) => h.num));
  return {
    count: hits.length,
    total: list.length,
    kind: sample.kind,
    sep: sample.kind === 'plain' ? sample.sep : '',
    open: sample.kind === 'bracket' ? sample.open : '',
    close: sample.kind === 'bracket' ? sample.close : '',
    space: sample.kind === 'bracket' ? sample.space : '',
    padded,
    width,
    max,
    next: max + 1,
  };
}

function seriesShapeText(series) {
  const num = series.padded ? 'NN' : 'N';
  return series.kind === 'bracket'
    ? `${series.open}${num}${series.close}${series.space || ' '}主题`
    : `${num}${series.sep}主题`;
}

/**
 * 分组名分配器：把模型 / 规则给出的原始组名规范化到当前现有分组体系：
 *  - 与现有分组核心词相同（忽略编号前缀、大小写、空白）→ 归入该现有分组（isNewGroup=false）
 *  - 否则视为新分组：按现有命名规律的编号格式补前缀、按大小写习惯修整，同批同类新组共用一个名字。
 * opts.restartNumber=true 用于整套重置分组：新组从 01 起连续编号。
 */
export function createGroupNameAllocator(existingNames = [], { restartNumber = false } = {}) {
  const real = [...new Set((existingNames || []).map((n) => String(n == null ? '' : n).trim()).filter(Boolean))];
  const style = analyzeNamingStyle(real);
  const allocated = new Map();
  let serial = style.series ? (restartNumber ? 1 : style.series.next) : 1;

  function formatNew(core) {
    let body = core;
    if (style.language === 'en' || (style.language === 'mixed' && style.pureEn >= style.pureZh)) {
      if (style.casing === 'title' && (caseOfName(body) === 'lower' || (caseOfName(body) === 'upper' && latinWords(body).length >= 2))) {
        body = titleEn(body);
      } else if (style.casing === 'lower') {
        body = body.toLowerCase();
      }
    }
    if (!style.series) return body;
    const num = serial;
    serial += 1;
    return `${formatSeriesPrefix(style.series, num)}${body}`;
  }

  return {
    style,
    existingNames: real,
    /** 返回 { group, isNewGroup }；空名原样返回 */
    normalize(raw) {
      const rawStr = String(raw == null ? '' : raw).trim();
      if (!rawStr) return { group: '', isNewGroup: false };
      const canon = resolveExistingGroupName(rawStr, real);
      if (canon) return { group: canon, isNewGroup: false };
      const core = cleanGroupCore(stripSeriesPrefix(rawStr));
      if (!core) return { group: '', isNewGroup: false };
      const canonCore = resolveExistingGroupName(core, real);
      if (canonCore) return { group: canonCore, isNewGroup: false };
      const key = normalizeGroupKey(core);
      if (allocated.has(key)) return { group: allocated.get(key), isNewGroup: true };
      const formatted = formatNew(core);
      allocated.set(key, formatted);
      return { group: formatted, isNewGroup: true };
    },
  };
}

export const GENERIC_TAGS = new Set([
  'free to play',
  'early access',
  'indie',
  'singleplayer',
  'multiplayer',
  'co-op',
  'online co-op',
  'local co-op',
  'pvp',
  'mmo',
  'steam achievements',
  'steam cloud',
  'full controller support',
]);

/** Steam 商店简中类型 -> 现有英文分组名常用写法（规则引擎起英文新组名用） */
const EN_GENRE = {
  动作: 'Action',
  冒险: 'Adventure',
  休闲: 'Casual',
  独立: 'Indie',
  大型多人在线: 'MMO',
  竞速: 'Racing',
  角色扮演: 'RPG',
  模拟: 'Simulation',
  体育: 'Sports',
  策略: 'Strategy',
  抢先体验: 'Early Access',
  免费开玩: 'Free to Play',
  动作角色扮演: 'Action RPG',
  动作冒险: 'Action Adventure',
  动画制作与建模: 'Animation',
  设计与插画: 'Design',
  教育: 'Education',
  游戏开发: 'Game Development',
  音频制作: 'Audio Production',
  软件培训: 'Software',
  实用工具: 'Utilities',
  视频制作: 'Video Production',
};

function latinWords(name) {
  return String(name || '').match(/[A-Za-z][A-Za-z'’]*/g) || [];
}

/** 单个英文分组名的大小写风格：title（每词首字母大写）/ upper（全大写）/ lower（全小写）/ mixed */
function caseOfName(name) {
  const words = latinWords(name);
  if (!words.length) return null;
  const long = words.filter((w) => w.replace(/['’]/g, '').length >= 2);
  const pool = long.length ? long : words;
  const isUpper = (w) => w === w.toUpperCase();
  const isLower = (w) => w === w.toLowerCase();
  const isTitle = (w) => /^[A-Z]/.test(w) && w.slice(1) === w.slice(1).toLowerCase();
  if (pool.every(isUpper)) return 'upper';
  if (pool.every(isTitle)) return 'title';
  if (pool.every(isLower)) return 'lower';
  return 'mixed';
}

function titleEn(s) {
  return String(s || '')
    .trim()
    .replace(/\s+/g, ' ')
    .split(' ')
    .map((w, i) => {
      if (/^[A-Z]{2,}$/.test(w)) return w; // 保留 RPG / MMO 这类缩写
      const low = w.toLowerCase();
      if (i > 0 && SMALL_WORDS.has(low)) return low;
      return low
        .split('-')
        .map((p) => (p ? p[0].toUpperCase() + p.slice(1) : p))
        .join('-');
    })
    .join(' ');
}

/**
 * 从现有分组名归纳命名风格。
 * language: en（绝大多少纯英文）/ zh（绝大多数纯中文）/ mixed / unknown（还没有分组）
 */
export function analyzeNamingStyle(names) {
  const list = (names || []).map((n) => String(n == null ? '' : n).trim()).filter(Boolean);
  const total = list.length;
  let pureEn = 0;
  let pureZh = 0;
  let mixed = 0;
  let tildePrefix = 0;
  let digitPrefix = 0;
  let seriesUpper = 0;
  const caseCount = { title: 0, upper: 0, lower: 0, mixed: 0 };
  const wordCounts = [];
  const connectors = { '&': 0, '/': 0, '+': 0, '-': 0 };

  for (const name of list) {
    const cjk = CJK_RE.test(name);
    const latin = LATIN_RE.test(name);
    if (cjk && !latin) pureZh++;
    else if (latin && !cjk) pureEn++;
    else if (cjk && latin) mixed++;
    if (/^~/.test(name)) tildePrefix++;
    if (/^\d+\s*-\s*[A-Za-z]/.test(name)) digitPrefix++;
    if (name.includes('&')) connectors['&']++;
    if (name.includes('/')) connectors['/']++;
    if (name.includes('+')) connectors['+']++;
    if (/[A-Za-z]-[A-Za-z]/.test(name)) connectors['-']++;
    if (latin && !cjk) {
      const c = caseOfName(name);
      if (c) {
        caseCount[c]++;
        const w = latinWords(name).length;
        if (w) wordCounts.push(w);
        if (c === 'upper' && w >= 2) seriesUpper++;
      }
    }
  }

  let language = 'unknown';
  if (total) {
    if (pureZh / total >= 0.8) language = 'zh';
    else if (pureEn / total >= 0.8) language = 'en';
    else language = 'mixed';
  }

  let casing = 'mixed';
  if (pureEn) {
    const best = ['title', 'upper', 'lower'].sort((a, b) => caseCount[b] - caseCount[a])[0];
    if (caseCount[best] / pureEn >= 0.6) casing = best;
  }

  wordCounts.sort((a, b) => a - b);
  const wordMin = wordCounts.length ? wordCounts[0] : 0;
  const wordMax = wordCounts.length ? wordCounts[wordCounts.length - 1] : 0;
  const wordMedian = wordCounts.length ? wordCounts[Math.floor((wordCounts.length - 1) / 2)] : 0;
  const series = detectSeriesStyle(list);

  return {
    names: list,
    total,
    language,
    pureEn,
    pureZh,
    mixed,
    casing,
    caseCount,
    wordMin,
    wordMax,
    wordMedian,
    connectors,
    tildePrefix,
    digitPrefix,
    seriesUpper,
    series,
  };
}

function pickExamples(list, pred, max) {
  const out = [];
  for (const n of list) {
    if (out.length >= max) break;
    if (pred(n)) out.push(n);
  }
  return out;
}

/**
 * 生成给大模型的【现有分组命名规律】段落（自然语言，具体到语言 / 长度 / 大小写 / 连接符 / 特殊记号）。
 * 没有现有分组时也给一段默认约定，保证同批提出的新组彼此风格一致。
 */
export function describeNamingConvention(names) {
  const st = analyzeNamingStyle(names);
  const list = st.names;
  if (!st.total) {
    return [
      '【现有分组命名规律】（当前还没有现有分组可参照）',
      '- 新分组名请用简短的主题词：中文 2–6 个字，或英文 1–2 个词；同一批提出的新组保持同一种语言与大小写风格。',
      '- 直接写玩法/题材/模式（如 Roguelite、Puzzle Gems），不要「新分组 1」「组 A」「其他」这类占位名。',
    ].join('\n');
  }

  const lines = [
    `【现有分组命名规律】（从现有 ${st.total} 个分组名归纳，新建分组时必须沿用，保证新组名放进现有列表里整齐一致）`,
  ];

  // 普通主题组的例子（排除 ~ 杂项堆、数字前缀、全大写系列名、带 / 的组合名，避免示例自相矛盾）
  const plain = (n) => !/^[~\d]/.test(n) && !n.includes('/') && caseOfName(n) !== 'upper';

  const allEn = st.pureEn === st.total;
  const allZh = st.pureZh === st.total;

  // 1) 语言 + 长度
  if (st.language === 'en') {
    const lenText =
      st.wordMin === st.wordMax
        ? `约 ${st.wordMedian} 个英文单词`
        : `${st.wordMin}–${st.wordMax} 个英文单词（多为 ${st.wordMedian} 个）`;
    const samples = pickExamples(list, (n) => plain(n) && caseOfName(n) === 'title' && latinWords(n).length >= 2 && latinWords(n).length <= 3, 2);
    const sampleText = samples.length ? `，例如 ${samples.join('、')}` : '';
    lines.push(
      `- 语言与长度：${allEn ? '全部为英文，没有任何中文' : '绝大多数为英文'}；长度为 ${lenText}${sampleText}。新分组名必须同样用英文的主题词或短语，不得出现中文、中英混写、拼音或用整句命名。`,
    );
  } else if (st.language === 'zh') {
    const samples = list.filter((n) => !LATIN_RE.test(n)).slice(0, 3);
    lines.push(
      `- 语言与长度：${allZh ? '全部为中文' : '绝大多数为中文'}（如 ${samples.join('、')}）。新分组名必须用中文的简短主题词（2–6 个字），不得夹带英文单词或中英混写。`,
    );
  } else {
    lines.push(
      `- 语言：现有分组中英混用（纯英文 ${st.pureEn} 个、纯中文 ${st.pureZh} 个）；新组名沿用数量更多的那种语言，同一个名字内部不要中英混写。`,
    );
  }

  // 2) 大小写
  if (st.pureEn > 0 && (st.language === 'en' || st.language === 'mixed')) {
    const titleEx = pickExamples(list, (n) => plain(n) && caseOfName(n) === 'title', 2);
    const upperEx = pickExamples(list, (n) => caseOfName(n) === 'upper', 1);
    if (st.casing === 'title') {
      let s = `- 大小写：英文名以每个单词首字母大写（Title Case）为主${titleEx.length ? `（如 ${titleEx.join('、')}）` : ''}`;
      if (upperEx.length && st.seriesUpper > 0) s += `；全大写留给系列名（如 ${upperEx[0]}），普通主题组不要全大写`;
      lines.push(s + '。');
    } else if (st.casing === 'upper') {
      lines.push(`- 大小写：英文名以全大写为主${upperEx.length ? `（如 ${upperEx.join('、')}）` : ''}。`);
    } else if (st.casing === 'lower') {
      lines.push('- 大小写：英文名以小写为主，新组名也保持小写。');
    } else {
      lines.push('- 大小写：现有英文名大小写风格不一，新组名请用首字母大写（如 Puzzle Gems）。');
    }
  }

  // 2.5) 编号前缀（如「05 | Action Adventure」）：编号是顺序标记，不是主题的一部分
  if (st.series) {
    const s = st.series;
    const serEx = pickExamples(list, (n) => !!parseSeriesPrefix(n), 3);
    const shape = seriesShapeText(s);
    lines.push(
      `- 编号前缀：现有分组名统一在主题词前加编号（如 ${serEx.join('、') || shape}），编号只是列表顺序标记，不是主题的一部分：` +
        `引用现有分组时 group 必须原样写带编号的完整组名（如 ${serEx[serEx.length - 1] || shape}），不得省略或改写编号；去掉编号后主题相同的就是同一个现有分组，不要当作新分组；` +
        `确实需要新建分组时，group 只写符合上述语言、大小写和连接符规律的主题词，不要自己编造编号或把编号当作主题的一部分，编号由程序按现有格式（如 ${shape}）自动补上。`,
    );
  }

  // 3) 连接符
  if (st.language === 'en' || st.language === 'mixed') {
    const parts = [];
    const ampEx = pickExamples(list, (n) => n.includes('&') && !n.includes('/'), 2);
    if (st.connectors['&'] > 0) parts.push(`用 "&" 连接两个主题${ampEx.length ? `（如 ${ampEx.join('、')}）` : ''}`);
    const slashEx = pickExamples(list, (n) => n.includes('/'), 1);
    if (st.connectors['/'] > 0) parts.push(`用 " / " 连接两个主题${slashEx.length ? `（如 ${slashEx[0]}）` : ''}`);
    if (st.connectors['+'] > 0) parts.push('用 " + " 连接两个主题');
    if (parts.length) {
      lines.push(`- 组合方式：需要合并两个主题时，${parts.join('；或')}；不要用逗号、长破折号或「A of B」长句。`);
    }
  }

  // 4) 特殊记号（前缀等）
  const markerParts = [];
  const tildeEx = pickExamples(list, (n) => /^~/.test(n), 1);
  if (st.tildePrefix > 0) markerParts.push(`"~" 前缀只用于待清理的杂项堆（如 ${tildeEx[0]}），新主题分组不要用`);
  const digitEx = pickExamples(list, (n) => /^\d+\s*-\s*[A-Za-z]/.test(n), 1);
  if (st.digitPrefix > 0) markerParts.push(`数字 + "-" 前缀只用于人数等属性限定（如 ${digitEx[0]}）`);
  if (markerParts.length) lines.push(`- 特殊记号：${markerParts.join('；')}。`);

  // 5) 命名内容与禁忌
  const contentEx = pickExamples(
    list,
    (n) => plain(n) && !/[&/+]/.test(n) && n.length <= 20,
    2,
  );
  lines.push(
    `- 命名内容：直接写玩法/题材/模式的主题词${contentEx.length ? `（如 ${contentEx.join('、')}）` : ''}，不要用「新分组 / 其他 / 未分类 / Group 1」这类占位名，不带引号、括号备注或 emoji；不要与现有分组重名，也不要为同一主题另起近义名。`,
  );

  return lines.join('\n');
}

/**
 * 判断一个新分组名是否违反现有命名规律；符合返回 null，违反返回可读原因。
 * style 可传 analyzeNamingStyle 的结果或直接传现有分组名数组。
 */
export function namingIssue(name, styleOrNames) {
  const st = Array.isArray(styleOrNames) || styleOrNames == null ? analyzeNamingStyle(styleOrNames || []) : styleOrNames;
  const n = String(name == null ? '' : name).trim();
  if (!n || !st || !st.total) return null;
  // 编号前缀由程序统一处理，这里只看主题词本身
  const core = stripSeriesPrefix(n);
  if (!core) return `新分组名「${n}」只有编号，缺少主题词`;
  const cjk = CJK_RE.test(core);
  const latin = LATIN_RE.test(core);

  if (st.language === 'en') {
    if (cjk) return `现有分组名均为英文，新分组名「${n}」不应使用中文`;
  } else if (st.language === 'zh') {
    if (cjk && latin) return `现有分组名均为中文，新分组名「${n}」不应中英混写`;
    if (latin && !cjk) return `现有分组名均为中文，新分组名「${n}」不应使用英文`;
  }

  const bare = core.replace(/[\s_-]*\d+$/, '').trim();
  if (PLACEHOLDER_RE.test(core) || PLACEHOLDER_RE.test(bare)) {
    return `新分组名「${n}」是占位名，不能概括玩法或题材`;
  }

  if (st.language === 'en' && latin && !cjk && st.casing === 'title') {
    const c = caseOfName(core);
    if (c === 'lower') return `现有分组名采用首字母大写（Title Case），新分组名「${n}」请改成首字母大写`;
    if (c === 'upper' && latinWords(core).length >= 2) return `现有分组名以首字母大写为主，全大写只留给系列名，新分组名「${n}」请改成首字母大写`;
  }

  return null;
}

/**
 * 规则引擎（无大模型）按现有分组命名规律起新组名。
 * 英文风格：优先用英文标签 / 类型的英文名，冲突时按现有连接符习惯拼接或加序号；中文风格沿用「XX类」。
 * 没有任何可用资料时返回 ''。
 */
export function pickNewGroupName({ genres = [], tags = [], existingNames = [], style } = {}) {
  const names = (existingNames || []).map((n) => String(n == null ? '' : n).trim()).filter(Boolean);
  const st = style || analyzeNamingStyle(names);
  const taken = new Set(names.map((n) => normalizeGroupKey(n)));
  const isTaken = (n) => !n || taken.has(normalizeGroupKey(n));
  const genreList = (genres || []).map((g) => String(g || '').trim()).filter(Boolean);
  const distinctTags = (tags || [])
    .map((t) => String(t || '').trim())
    .filter((t) => t && !GENERIC_TAGS.has(t.toLowerCase()) && !CJK_RE.test(t) && /[A-Za-z]/.test(t));

  const useZh = st.language === 'zh' || (st.language === 'mixed' && st.pureZh > st.pureEn);

  // 有编号约定（如「05 | Action Adventure」）时给新组名补上下一个编号
  const withSeries = (name) => {
    const s = st.series;
    if (!s || !name) return name;
    const core = stripSeriesPrefix(name);
    const prefix = formatSeriesPrefix(s, s.next);
    const cand = `${prefix}${core}`;
    return isTaken(cand) ? name : cand;
  };

  if (useZh || st.language === 'unknown') {
    let base = '';
    if (genreList.length) base = `${genreList[0]}类`;
    else if (distinctTags.length) base = `${distinctTags[0]}类`;
    if (!base) return '';
    return withSeries(isTaken(base) ? `${base}（新）` : base);
  }

  // 英文（或混合但英文为主）风格
  const singles = [];
  for (const t of distinctTags) singles.push(titleEn(t));
  for (const g of genreList) {
    const e = EN_GENRE[g];
    if (e) singles.push(e);
  }
  const uniq = [...new Set(singles)].filter((s) => s && !CJK_RE.test(s));
  if (!uniq.length) return '';

  const first = uniq.find((s) => !isTaken(s));
  if (first) return withSeries(first);

  const glue =
    st.connectors['&'] > 0 ? ' & ' : st.connectors['/'] > 0 ? ' / ' : st.connectors['+'] > 0 ? ' + ' : ' ';
  for (let i = 0; i < uniq.length; i++) {
    for (let j = i + 1; j < uniq.length; j++) {
      const combo = `${uniq[i]}${glue}${uniq[j]}`;
      if (!isTaken(combo)) return withSeries(combo);
    }
  }
  for (let k = 2; k < 10; k++) {
    const cand = `${uniq[0]} ${k}`;
    if (!isTaken(cand)) return withSeries(cand);
  }
  return withSeries(uniq[0]);
}
