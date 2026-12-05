// A local ACP adapter that asks the person a question (ask_user, through its real MCP
// server) on each prompt, and writes the answer it gets to context-events.jsonl.
const fs = require('node:fs');
const path = require('node:path');
const readline = require('node:readline');
const log = path.join(process.env.HOME, 'context-events.jsonl');
const sessionId = `asking-fixture-${process.pid}`;
const event = (kind, fields = {}) => fs.appendFileSync(log, `${JSON.stringify({kind, ...fields})}\n`);
const write = value => process.stdout.write(`${JSON.stringify(value)}\n`);
const result = (id, value) => write({jsonrpc: '2.0', id, result: value});
const reply = text => write({jsonrpc: '2.0', method: 'session/update', params: {sessionId, update: {sessionUpdate: 'agent_message_chunk', content: {type: 'text', text}}}});
let server, headers, next = 0;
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
async function ask(id) {
    headers = {'Content-Type': 'application/json', 'Accept': 'application/json, text/event-stream'};
    for (const header of server.headers || []) headers[header.name] = header.value;
    if (!server.url.startsWith('http://127.0.0.1:')) throw new Error('Only localhost is allowed');
    await rpc('initialize', {protocolVersion: '2024-11-05', capabilities: {}, clientInfo: {name: 'asking-fixture', version: '1'}});
    await rpc('notifications/initialized', {}, true);
    event('asking');
    const answer = await rpc('tools/call', {name: 'ask_user', arguments: {question: 'Which opening?', choices: [{label: 'Bold'}, {label: 'Calm'}]}});
    const text = (answer.result?.content || []).filter(part => part.type === 'text').map(part => part.text).join('\n');
    event('answer', {text, error: answer.error || null});
    reply(`Going with it: ${text}`);
    result(id, {stopReason: 'end_turn'});
}
readline.createInterface({input: process.stdin}).on('line', line => {
    let request;
    try { request = JSON.parse(line); } catch { return; }
    if (request.method === 'initialize') result(request.id, {protocolVersion: 1, agentCapabilities: {mcpCapabilities: {http: true}}, agentInfo: {name: 'asking-fixture', version: '1'}});
    else if (request.method === 'session/new') { server = request.params.mcpServers.find(item => item.type === 'http'); result(request.id, {sessionId}); }
    else if (request.method === 'session/prompt') ask(request.id).catch(error => event('error', {message: error.message}));
    else if (request.id !== undefined) write({jsonrpc: '2.0', id: request.id, error: {code: -32601, message: 'Unsupported fixture method'}});
});
// The fixture must not outlive the app killed by Ui::drop while a question is open.
process.stdin.on('end', () => process.exit(0));
