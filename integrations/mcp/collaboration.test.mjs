import assert from "node:assert/strict";
import { spawnSync, spawn } from "node:child_process";
import { mkdtempSync, mkdirSync, readFileSync, writeFileSync, unlinkSync, existsSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";

const root = mkdtempSync(join(tmpdir(), "pasteatlas-collaboration-"));
const dir = join(root, "mcp-collaboration");
mkdirSync(dir);
const leasePath = join(dir, "share.json");
const pendingPath = join(dir, "proposal.json");
const script = fileURLToPath(new URL("./pasteatlas-collaboration.mjs", import.meta.url));
const groupId = "12345678-1234-1234-1234-123456789012";
const grantId = "87654321-4321-4321-4321-210987654321";
const req = (id, method, params) => ({jsonrpc: "2.0", id, method, params});
const init = req(1, "initialize", {protocolVersion: "2025-11-25"});
const ready = {jsonrpc: "2.0", method: "notifications/initialized"};
const call = (id, name, args = {}) => req(id, "tools/call", {name, arguments: args});
const grant = (overrides = {}) => {
  writeFileSync(leasePath, JSON.stringify({format:"pasteatlas.mcp-share.v1",grantId,expiresAt:Date.now()+60_000,appVersion:"0.4.0",groups:[{id:groupId,name:"Synthetic Parts"}],items:[],...overrides}));
};
function run(...lines) {
  const result = spawnSync(process.execPath, [script,dir], {input:[init,ready,...lines].map(JSON.stringify).join("\n")+"\n",encoding:"utf8",timeout:5000});
  assert.equal(result.status,0,result.stderr);
  return result.stdout.trim().split("\n").map(JSON.parse).slice(1);
}
const response = (r) => JSON.parse(r.result.content[0].text);
test("deny by default and expired grants; list only deliberately shared groups", () => {
  assert.equal(run(call(2,"list_shared_groups"))[0].result.isError,true);
  grant({expiresAt:Date.now()-1});
  assert.equal(run(call(2,"list_shared_groups"))[0].result.isError,true);
  grant();
  const [r]=run(call(2,"list_shared_groups"));
  assert.deepEqual(response(r),[{id:groupId,name:"Synthetic Parts"}]);
});
test("scope and exact fields enforced; only one no-overwrite pending proposal", () => {
  grant();
  const [unshared, unknown, accepted, rejected]=run(
    call(2,"draft_rename_group",{groupId:"00000000-0000-0000-0000-000000000000",name:"x"}),
    call(3,"draft_create_group",{name:"x",path:"other"}),
    call(4,"draft_rename_group",{groupId,name:"Parts archive"}),
    call(5,"draft_create_group",{name:"another"}));
  assert.equal(unshared.result.isError,true);
  assert.equal(unknown.result.isError,true);
  assert.equal(accepted.result.isError,false);
  assert.equal(rejected.result.isError,true);
  const p=JSON.parse(readFileSync(pendingPath,"utf8"));
  assert.equal(p.grantId,grantId);
  assert.deepEqual(p.action,{kind:"renameGroup",groupId,name:"Parts archive"});
  unlinkSync(pendingPath);
});
test("live revocation is rechecked on every call in the same MCP session",async () => {
  grant();
  const child=spawn(process.execPath,[script,dir],{stdio:["pipe","pipe","pipe"]});
  const nextLine=()=>new Promise((resolve,reject)=>{let buffer="";const data=(v)=>{buffer+=v; if(buffer.includes("\n")){child.stdout.off("data",data);resolve(JSON.parse(buffer.trim()));}};child.stdout.on("data",data);child.once("error",reject);});
  child.stdin.write(JSON.stringify(init)+"\n");await nextLine();
  child.stdin.write(JSON.stringify(ready)+"\n"+JSON.stringify(call(2,"list_shared_groups"))+"\n");
  assert.equal((await nextLine()).result.isError,false);
  unlinkSync(leasePath);
  child.stdin.write(JSON.stringify(call(3,"list_shared_groups"))+"\n");
  assert.equal((await nextLine()).result.isError,true);
  child.stdin.end();
});
test("no tool exposes clipboard, filesystem, arbitrary SQL, or execution and malformed grant denied", () => {
  grant({groups:[{id:groupId,name:"PIN: 123456",content:"never exposed"}]});
  const [bad, listing, forbidden]=run(call(2,"list_shared_groups"),req(3,"tools/list"),call(4,"read_file",{path:"secret"}));
  assert.equal(bad.result.isError,true);
  assert.ok(listing.result.tools.every(t=>!/(read_file|execute|sql)/i.test(t.name)));
  assert.ok(forbidden.error);
});
test("theme and plugin proposals are inert, bounded and cannot carry a path or executable",()=>{
  grant();
  const [theme]=run(call(2,"draft_theme",{name:"Test palette",css:".theme { color: yellow; }"}));
  assert.equal(theme.result.isError,false);
  const p=JSON.parse(readFileSync(pendingPath,"utf8"));
  assert.deepEqual(p.action,{kind:"theme",name:"Test palette",css:".theme { color: yellow; }"});
  unlinkSync(pendingPath);
  const [invalid, accepted]=run(
    call(2,"draft_plugin",{name:"Draft",kind:"workflow",version:"0.1.0",description:"Synthetic",script:"forbidden"}),
    call(3,"draft_plugin",{name:"Draft",kind:"workflow",version:"0.1.0",description:"Synthetic"}));
  assert.equal(invalid.result.isError,true);
  assert.equal(accepted.result.isError,false);
  assert.deepEqual(JSON.parse(readFileSync(pendingPath,"utf8")).action,{kind:"plugin",name:"Draft",pluginKind:"workflow",version:"0.1.0",description:"Synthetic"});
  unlinkSync(pendingPath);
});
test("search only reviewed snapshot, deny oversized or unsafe entries and out-of-scope move", () => {
  const targetId="22222222-2222-2222-2222-222222222222";
  const itemId="33333333-3333-3333-3333-333333333333";
  const sample={id:itemId,groupId,kind:"text",text:"Synthetic approved part note"};
  grant({groups:[{id:groupId,name:"Synthetic Parts"},{id:targetId,name:"Archive"}],items:[sample]});
  const [all, matching, missing, invalid, moved, second] = run(
    call(2,"list_shared_items"),
    call(3,"search_shared_items",{query:"approved"}),
    call(4,"search_shared_items",{query:"unrelated"}),
    call(5,"draft_move_items",{itemIds:[itemId,"44444444-4444-4444-4444-444444444444"],groupId:targetId}),
    call(6,"draft_move_items",{itemIds:[itemId],groupId:targetId}),
    call(7,"draft_move_items",{itemIds:[itemId],groupId:groupId}));
  assert.deepEqual(response(all),[sample]);
  assert.deepEqual(response(matching),[sample]);
  assert.deepEqual(response(missing),[]);
  assert.equal(invalid.result.isError,true);
  assert.equal(moved.result.isError,false);
  assert.equal(second.result.isError,true);
  assert.deepEqual(JSON.parse(readFileSync(pendingPath,"utf8")).action,{kind:"moveItems",itemIds:[itemId],groupId:targetId});
  unlinkSync(pendingPath);
  for(const unsafe of [
    {...sample,text:"OTP code: 123456"},
    {...sample,text:"password: synthetic"},
    {...sample,text:"x".repeat(513)},
    {...sample,groupId:targetId},
    {...sample,sourceAppId:"secret-path"},
  ]) {
    grant({items:[unsafe]});
    assert.equal(run(call(2,"list_shared_items"))[0].result.isError,true);
  }
});
test("reviewed OCR text is searchable but cannot be moved or include image bytes", () => {
  const itemId="33333333-3333-3333-3333-333333333333", targetId="22222222-2222-2222-2222-222222222222";
  const sample={id:itemId,groupId,kind:"imageOcr",text:"Synthetic invoice part"};
  grant({groups:[{id:groupId,name:"Synthetic Parts"},{id:targetId,name:"Archive"}],items:[sample]});
  const [all,found,move]=run(call(2,"list_shared_items"),call(3,"search_shared_items",{query:"invoice"}),call(4,"draft_move_items",{itemIds:[itemId],groupId:targetId}));
  assert.deepEqual(response(all),[sample]);
  assert.deepEqual(response(found),[sample]);
  assert.equal(move.result.isError,true);
  for(const invalid of [{...sample,rawImage:"bytes"},{...sample,contentHash:"hash"},{...sample,text:"OTP 123456"},{...sample,kind:"image"},{...sample,text:"x".repeat(513)}]) {
    grant({items:[invalid]});
    assert.equal(run(call(2,"list_shared_items"))[0].result.isError,true);
  }
});
test("extension pack is validated and previewed locally, then queued as inert canonical draft",()=>{
  grant();
  const manifest={format:"paste3000.pack.v1",id:"synthetic.clean",name:"Synthetic cleaner",version:"1.0.0",
    compatibility:{min:"0.4.0",maxExclusive:"1.0.0"},kind:"text-transform",permissions:["text:transform"],
    payload:{operations:["trim","uppercase"]}};
  const [invalid, preview, queued]=run(
    call(2,"draft_extension_pack",{manifest:{...manifest,payload:{operations:["shell"]}}}),
    call(3,"preview_extension_pack",{manifest,fixture:{text:" synthetic "}}),
    call(4,"draft_extension_pack",{manifest}));
  assert.equal(invalid.result.isError,true);
  assert.equal(preview.result.isError,false);
  assert.equal(response(preview).applied,false);
  assert.equal(queued.result.isError,false);
  const p=JSON.parse(readFileSync(pendingPath,"utf8"));
  assert.equal(p.action.kind,"extensionPack");
  assert.deepEqual(p.action.manifest,manifest);
  unlinkSync(pendingPath);
  grant({appVersion:"0.3.2"});
  assert.equal(run(call(2,"draft_extension_pack",{manifest}))[0].result.isError,true);
});
process.on("exit",()=>{if(existsSync(root)) rmSync(root,{recursive:true,force:true});});
