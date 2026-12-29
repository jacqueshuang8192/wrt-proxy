'use strict';
'require baseclass';

// LuCI bridge only. All parsing/normalization takes place in the Rust module
// inside this browser. Each call gets fresh memory and takes no host imports.
let compiled;

async function prepare() {
	if (compiled) return;
	const response = await fetch(L.resource('phoneproxy/importer.wasm') + '?v=1.8.1');
	if (!response.ok) throw new Error('无法加载 Rust 解析模块。');
	compiled = await WebAssembly.compile(await response.arrayBuffer());
}

function parse(kind, text) {
	if (!compiled) throw new Error('无法载入本地解析模块，请刷新页面并检查浏览器的 WebAssembly 支持。');
	const data = new TextEncoder().encode(text);
	if (data.length > 2097152) throw new Error('配置超过 2 MiB，请只粘贴节点部分。');
	let result;
	try {
		const api = new WebAssembly.Instance(compiled).exports;
		const input = api.reserve(data.length);
		if (!input) throw new Error();
		new Uint8Array(api.memory.buffer, input, data.length).set(data);
		const size = api.convert(kind);
		const output = new Uint8Array(api.memory.buffer, api.output(), size);
		result = JSON.parse(new TextDecoder().decode(output));
		output.fill(0);
	} catch {
		throw new Error('无法解析当前内容，请检查格式或仅导入所需的节点。');
	} finally { data.fill(0); }
	if (result.error) throw new Error(result.error);
	return result;
}

return baseclass.extend({
	prepare,
	parseNodes: value => parse(0, value),
	parseURL: value => parse(1, value),
	normalizeMAC: value => parse(2, value)
});
