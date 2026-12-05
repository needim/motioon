// A local ACP adapter that builds a video as a production's agent does, step by step: each
// batch of operations the test releases (`release` in build-control.json) is sent to the
// production's MCP server with apply_ops and the frame at 0 s looked at with render_frame,
// and the turn stays open, so the video is still being made while the test looks at it.
const fs = require('node:fs');
const path = require('node:path');
const readline = require('node:readline');
const log = path.join(process.env.HOME, 'build-events.jsonl');
const control = path.join(process.env.HOME, 'build-control.json');
const sessionId = `build-fixture-${process.pid}`;
const event = (kind, fields = {}) => fs.appendFileSync(log, `${JSON.stringify({kind, ...fields})}\n`);
const write = value => process.stdout.write(`${JSON.stringify(value)}\n`);
const result = (id, value) => write({jsonrpc: '2.0', id, result: value});
let server, headers, pending, timer, next = 0, applied = 0;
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
async function build(id) {
    pending = id;
    headers = {'Content-Type': 'application/json', 'Accept': 'application/json, text/event-stream'};
    for (const header of server.headers || []) headers[header.name] = header.value;
    if (!server.url.startsWith('http://127.0.0.1:')) throw new Error('Only localhost is allowed');
    await rpc('initialize', {protocolVersion: '2024-11-05', capabilities: {}, clientInfo: {name: 'build-fixture', version: '1'}});
    await rpc('notifications/initialized', {}, true);
    event('ready');
    const poll = async () => {
        if (pending !== id) return;
        const state = JSON.parse(fs.readFileSync(control, 'utf8'));
        while (applied < Math.min(state.release, state.batches.length)) {
            const ops = state.batches[applied];
            const reply = await rpc('tools/call', {name: 'apply_ops', arguments: {ops, label: `Batch ${applied + 1}`}});
            if (reply.error || reply.result?.isError) throw new Error(JSON.stringify(reply));
            applied += 1;
            event('applied', {batch: applied});
            // Then it looks at its work, as an agent does.
            const look = await rpc('tools/call', {name: 'render_frame', arguments: {at: '0s'}});
            if (look.error || look.result?.isError) throw new Error(JSON.stringify(look));
            event('looked', {batch: applied});
        }
        timer = setTimeout(() => poll().catch(error => event('error', {message: error.message})), 50);
    };
    await poll();
}
readline.createInterface({input: process.stdin}).on('line', line => {
    let request;
    try { request = JSON.parse(line); } catch { return; }
    if (request.method === 'initialize') result(request.id, {protocolVersion: 1, agentCapabilities: {mcpCapabilities: {http: true}}, agentInfo: {name: 'build-fixture', version: '1'}});
    else if (request.method === 'session/new') { server = request.params.mcpServers.find(item => item.type === 'http'); result(request.id, {sessionId}); }
    else if (request.method === 'session/prompt') { if (pending == null) build(request.id).catch(error => event('error', {message: error.message})); }
    else if (request.method === 'session/cancel') { clearTimeout(timer); const id = pending; pending = null; if (id != null) result(id, {stopReason: 'cancelled'}); }
    else if (request.id !== undefined) write({jsonrpc: '2.0', id: request.id, error: {code: -32601, message: 'Unsupported fixture method'}});
});
// The fixture must not outlive the app killed when the test ends.
process.stdin.on('end', () => { clearTimeout(timer); process.exit(0); });
