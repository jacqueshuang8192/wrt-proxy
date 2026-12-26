// Runs in the LuCI browser. Only the selected outgoing node goes over RPC.
import { parseDocument } from 'yaml';

export function parseNodes(source) {
  if (typeof source !== 'string' || !source.trim()) throw new Error('请粘贴配置或选择 YAML 文件。');
  if (source.length > 2 * 1024 * 1024) throw new Error('配置超过 2 MiB，请只粘贴 proxies 部分。');
  let data;
  try {
    const doc = parseDocument(source, {
      merge: true, prettyErrors: false, logLevel: 'silent', stringKeys: true
    });
    if (doc.errors.length) throw new Error();
    data = doc.toJS({ maxAliasCount: 100 });
  } catch {
    throw new Error('无法解析 YAML 或 JSON，请检查缩进、引号和重复项。');
  }
  const candidates = Array.isArray(data) ? [...data]
    : Array.isArray(data?.proxies) ? [...data.proxies]
    : data?.type && data?.server ? [data] : [];
  for (const p of Object.values(data?.['proxy-providers'] || {})) {
    if (Array.isArray(p?.payload)) candidates.push(...p.payload);
  }
  const nodes = [];
  for (const p of candidates) {
    if (!p || typeof p !== 'object' || typeof p.type !== 'string' || typeof p.server !== 'string') continue;
    if (!/^[0-9]{1,5}$/.test(String(p.port)) || +p.port < 1 || +p.port > 65535) continue;
    const copy = { ...p, name: String(p.name || p.server), port: +p.port, type: p.type.toLowerCase() };
    // A plain numeric password in YAML is common. A quoted password is
    // required when leading zeroes or a large numeric value must be preserved.
    for (const field of ['username', 'password', 'uuid']) {
      if (typeof copy[field] === 'number') {
        if (!Number.isSafeInteger(copy[field])) throw new Error('请给数字形式的账号或密码加引号后再导入。');
        copy[field] = String(copy[field]);
      }
    }
    try {
      if (new TextEncoder().encode(JSON.stringify(copy)).length <= 24576) nodes.push(copy);
    } catch { /* Ignore cyclic or oversize nodes. */ }
  }
  if (!nodes.length)
    throw new Error('没有找到可用节点。请粘贴带有 server 和 port 的 proxies 列表或单个节点。仅包含远程订阅引用的配置需要先展开。');
  return nodes;
}

export function parseURL(raw) {
  const text = raw.trim();
  const match = text.match(/^(socks5|socks5h|http|https):\/\/([^/?#\s]+)\/?$/i);
  if (!match) throw new Error('请粘贴完整的 socks5://、http:// 或 https:// 地址，不带路径。');
  try {
    const type = match[1].toLowerCase().startsWith('socks') ? 'socks5' : 'http';
    const tls = match[1].toLowerCase() === 'https';
    // Use a non-special scheme so URL retains explicitly supplied port 80.
    const u = new URL('proxy://' + match[2]);
    const server = u.hostname.replace(/^\[|\]$/g, '');
    const port = +(u.port || (type === 'socks5' ? 1080 : tls ? 443 : 80));
    if (!server || !port || !/^[a-zA-Z0-9_.:-]+$/.test(server)) throw new Error();
    return { type, server, port, tls, username: decodeURIComponent(u.username), password: decodeURIComponent(u.password) };
  } catch {
    throw new Error('请检查服务器、端口和账号，密码中的特殊字符可使用 URL 编码。');
  }
}

export function normalizeMAC(raw) {
  const s = raw.trim().toUpperCase().replaceAll('-', ':');
  const m = /^[0-9A-F]{12}$/.test(s) ? s.match(/../g).join(':') : s;
  if (!/^[0-9A-F][02468ACE](:[0-9A-F]{2}){5}$/.test(m) || m === '00:00:00:00:00:00')
    throw new Error('请输入有效的手机 MAC 地址，例如 02:11:22:33:44:55。');
  return m;
}
