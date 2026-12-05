// A local readonly ACP adapter. A turn stays open until the test releases it, and probes
// its real MCP document while the UI queues messages on other result versions.
const fs = require('node:fs');
const path = require('node:path');
const readline = require('node:readline');
const log = path.join(process.env.HOME, 'context-events.jsonl');
const control = path.join(process.env.HOME, 'context-control.json');
const sessionId = `context-fixture-${process.pid}`;
const event = (kind, fields = {}) => fs.appendFileSync(log, `${JSON.stringify({kind, ...fields})}\n`);
const write = value => process.stdout.write(`${JSON.stringify(value)}\n`);
const result = (id, value) => write({jsonrpc: '2.0', id, result: value});
const reply = text => write({jsonrpc: '2.0', method: 'session/update', params: {sessionId, update: {sessionUpdate: 'agent_message_chunk', content: {type: 'text', text}}}});
let server, headers, pending, timer, turn = 0, next = 0;
async function rpc(method, params, notify = false) {
    const body = {jsonrpc: '2.0', method, params};
    if (!notify) body.id = ++next;
    const response = await fetch(server.url, {method: 'POST', headers, body: JSON.stringify(body)});
    if (!response.ok) throw new Error(`MCP HTTP ${response.status}`);
    const session = response.headers.get('mcp-session-id');
    if (session) headers['Mcp-Session-Id'] = session;
    const text = await response.text();
    if (!text.trim()) return {};
    if (text.startsWith('{')) return JSON.parse(text);
    const messages = text.split('\n').filter(line => line.startsWith('data:') && line.slice(5).trim()).map(line => JSON.parse(line.slice(5)));
    return messages.find(message => message.id === body.id);
}
async function hold(id, prompt) {
    pending = id;
    const current = ++turn;
    headers = {'Content-Type': 'application/json', 'Accept': 'application/json, text/event-stream'};
    for (const header of server.headers || []) headers[header.name] = header.value;
    if (!server.url.startsWith('http://127.0.0.1:')) throw new Error('Only localhost is allowed');
    await rpc('initialize', {protocolVersion: '2024-11-05', capabilities: {}, clientInfo: {name: 'context-fixture', version: '1'}});
    await rpc('notifications/initialized', {}, true);
    reply(`Reply for turn ${current}: `);
    let previous;
    const poll = async () => {
        if (pending !== id) return;
        const state = JSON.parse(fs.readFileSync(control, 'utf8'));
        if (state.probe !== previous) {
            previous = state.probe;
            const overview = await rpc('tools/call', {name: 'get_overview', arguments: {}});
            if (overview.error || overview.result?.isError) throw new Error(JSON.stringify(overview));
            const text = overview.result.content.filter(part => part.type === 'text').map(part => part.text).join('\n');
            event('probe', {turn: current, probe: state.probe, document: text.split('\n').find(line => line.startsWith('Project ')), prompt});
        }
        if (state.finish >= current) {
            pending = null;
            if (state.error_turn === current) write({jsonrpc: '2.0', id, error: {code: -32603, message: `Fixture failure in turn ${current}`}});
            else { reply('complete.'); result(id, {stopReason: 'end_turn'}); }
            return;
        }
        timer = setTimeout(() => poll().catch(error => event('error', {message: error.message})), 50);
    };
    await poll();
}
readline.createInterface({input: process.stdin}).on('line', line => {
    let request;
    try { request = JSON.parse(line); } catch { return; }
    if (request.method === 'initialize') result(request.id, {protocolVersion: 1, agentCapabilities: {mcpCapabilities: {http: true}}, agentInfo: {name: 'context-fixture', version: '1'}});
    else if (request.method === 'session/new') { server = request.params.mcpServers.find(item => item.type === 'http'); result(request.id, {sessionId}); }
    else if (request.method === 'session/prompt') hold(request.id, request.params.prompt).catch(error => event('error', {message: error.message}));
    else if (request.method === 'session/cancel') { clearTimeout(timer); const id = pending; pending = null; if (id != null) { reply('stopped.'); result(id, {stopReason: 'cancelled'}); } }
    else if (request.id !== undefined) write({jsonrpc: '2.0', id: request.id, error: {code: -32601, message: 'Unsupported fixture method'}});
});
// The fixture must not outlive the app killed by Ui::drop while a turn is held.
process.stdin.on('end', () => { clearTimeout(timer); process.exit(0); });
