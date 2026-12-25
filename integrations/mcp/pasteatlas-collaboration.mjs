/** Local consent bridge: owner-reviewed text only, one pending proposal, no clipboard/db/network access. */
import { constants, closeSync, fstatSync, lstatSync, openSync, readSync, realpathSync, writeFileSync } from "node:fs";
import { basename, isAbsolute, join, normalize } from "node:path";
import { randomUUID } from "node:crypto";
import { TextDecoder } from "node:util";
import { validatePack, dryRunPack } from "./packs.mjs";

const [,, directory, ...extra] = process.argv;
const MAX = 64 * 1024, TTL = 10 * 60 * 1000, MAX_GROUPS = 32, MAX_ITEMS = 8, MAX_ITEM_BYTES = 512;
const VERSIONS = ["2025-11-25","2025-06-18","2025-03-26","2024-11-05"];
const decoder = new TextDecoder("utf-8", { fatal:true });
const record = v => v !== null && typeof v === "object" && !Array.isArray(v);
const exact = (v,keys) => record(v) && Object.keys(v).length===keys.length && keys.every(k=>Object.hasOwn(v,k));
const uuid = v=>typeof v==="string"&&/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/.test(v);
const name = v=>typeof v==="string"&&v.trim()===v&&v.length>0&&v.length<=32&&!/^\d{4,8}$/.test(v)&&!/[\u0000-\u001f\u007f]/.test(v)
  &&!/(?:password|passwd|secret|token|otp|verification code|密码|验证码)\s*[:=：]|(?:sk-|ghp_|github_pat_|AKIA)[A-Za-z0-9_]{12,}/i.test(v);
const bounded = (v,max)=>typeof v==="string"&&v.trim().length>0&&Buffer.byteLength(v,"utf8")<=max&&!v.includes("\u0000");
const safeText = v => bounded(v,MAX_ITEM_BYTES)
  && !/[\u0000-\u0008\u000b\u000c\u000e-\u001f\u007f\u200b-\u200f\u202a-\u202e\u2060-\u206f\ufeff]/.test(v)
  && !/\b\d{4,8}\b/.test(v)
  && !/(?:\b(?:otp|verification code|one[ -]?time|passcode|password|passwd|secret|token|api[ _-]?key|bearer|cookie|authorization|recovery code|pin)\b|验证码|密码|口令|密钥|凭据|authorization|-----BEGIN|\b(?:sk-|ghp_|github_pat_|AKIA|ASIA|xox[baprs]-)[A-Za-z0-9_-]{8,}|\beyJ[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+)/i.test(v);
const safeOcr = v => safeText(v) && !/(?:(?:verificationcode|onetimepassword|securitycode|passcode|password|otp|\u9a8c\u8bc1\u7801|\u52a8\u6001\u53e3\u4ee4|\u4e00\u6b21\u6027\u5bc6\u7801|\u767b\u5f55\u7801|\u5bc6\u7801))/i.test(v.replace(/\s|-/g,""))
  && !/^\d{4,8}$/.test(v.replace(/\s/g,""));
function root(){
  if(extra.length || !directory || !isAbsolute(directory)||basename(normalize(directory))!=="mcp-collaboration") throw Error("Unavailable");
  if(!lstatSync(directory).isDirectory()||realpathSync(directory)!==normalize(directory))throw Error("Unavailable");
  return directory;
}
function readFixed(file){
  const before=lstatSync(file);
  if(!before.isFile()||before.size>MAX)throw Error("Unavailable");
  const fd=openSync(file,constants.O_RDONLY|(constants.O_NOFOLLOW??0)|(constants.O_NONBLOCK??0));
  try {
    const after=fstatSync(fd);
    if(!after.isFile()||after.ino!==before.ino||after.dev!==before.dev||after.size>MAX)throw Error("Unavailable");
    const buf=Buffer.alloc(MAX+1);let n=0;
    while(n<buf.length){const count=readSync(fd,buf,n,buf.length-n,null);if(!count)break;n+=count;}
    if(n>MAX)throw Error("Unavailable");
    return JSON.parse(decoder.decode(buf.subarray(0,n)));
  } finally {closeSync(fd);}
}
function share(){
  const s=readFixed(join(root(),"share.json"));
  if(!exact(s,["format","grantId","expiresAt","appVersion","groups","items"])||s.format!=="pasteatlas.mcp-share.v1"||!uuid(s.grantId)
    ||typeof s.appVersion!=="string"||!/^\d{1,6}\.\d{1,6}\.\d{1,6}$/.test(s.appVersion)
    ||!Number.isSafeInteger(s.expiresAt)||s.expiresAt<=Date.now()||s.expiresAt>Date.now()+TTL
    ||!Array.isArray(s.groups)||s.groups.length>MAX_GROUPS
    ||!s.groups.every(g=>exact(g,["id","name"])&&uuid(g.id)&&name(g.name))
    ||new Set(s.groups.map(g=>g.id)).size!==s.groups.length
    ||!Array.isArray(s.items)||s.items.length>MAX_ITEMS
    ||!s.items.every(item=>exact(item,["id","groupId","kind","text"])&&["text","imageOcr"].includes(item.kind)&&uuid(item.id)&&s.groups.some(g=>g.id===item.groupId)&&safeText(item.text)&&(item.kind!=="imageOcr"||safeOcr(item.text)))
    ||new Set(s.items.map(item=>item.id)).size!==s.items.length)throw Error("Unavailable");
  return s;
}
const schema=(properties,required=Object.keys(properties))=>({type:"object",properties,required,additionalProperties:false});
const str=(maxLength)=>({type:"string",minLength:1,maxLength});
const fields = {
  list_shared_groups: ["Only metadata for current user-selected groups; no clipboard text or files.",schema({})],
  list_shared_items: ["List only individual plain-text or OCR-text entries reviewed and shared by the owner during the current grant; not live history.",schema({})],
  search_shared_items: ["Search only reviewed shared entries by a literal case-insensitive substring, no regex.",schema({query:str(128)})],
  draft_move_items: ["Propose moving only explicitly shared plain-text item IDs to a shared group; app independently revalidates and requires owner confirmation.",schema({itemIds:{type:"array",items:str(36),minItems:1,maxItems:8,uniqueItems:true},groupId:str(36)})],
  draft_create_group: ["Submit a new empty group proposal. Requires user review in PasteAtlas.",schema({name:str(32)})],
  draft_rename_group: ["Propose a new name for one shared group; never apply automatically.",schema({groupId:str(36),name:str(32)})],
  draft_category_rule: ["Propose a new regex rule targeting a shared group; app validates and owner reviews. No regex evaluation here.",schema({groupId:str(36),name:str(32),pattern:str(512)})],
  draft_theme: ["Submit inert CSS text for manual review by the app. No automatic installation or evaluation.",schema({name:str(32),css:str(4096)})],
  draft_extension_pack: ["Validate a declarative extension manifest against the current app version; submit an inert canonical pack for owner review. No installation.",schema({manifest:{type:"object"}})],
  preview_extension_pack: ["Validate and dry-run a declarative pack using only a caller-supplied synthetic fixture; never read clipboard or run arbitrary code.",schema({manifest:{type:"object"},fixture:{type:"object"}})],
  draft_plugin: ["Propose metadata for a declarative plugin only; no code, scripts, file paths or installation.",schema({name:str(32),version:str(40),kind:{enum:["theme","categoryRules","textTransform","workflow"]},description:str(512)})],
};
const send=v=>process.stdout.write(JSON.stringify(v)+"\n");
const result=(id,v)=>send({jsonrpc:"2.0",id,result:v});
const error=(id,code,message)=>send({jsonrpc:"2.0",id,error:{code,message}});
const content=(id,data,isError=false)=>result(id,{isError,content:[{type:"text",text:JSON.stringify(data)}]});
const deny=id=>content(id,{message:"Access denied, no current share, invalid proposal, or pending review."},true);
let phase="initial";
function proposal(tool,a,s){
  const shared=id=>uuid(id)&&s.groups.some(g=>g.id===id);
  if(tool==="draft_move_items"&&exact(a,["itemIds","groupId"])&&shared(a.groupId)&&Array.isArray(a.itemIds)
    &&a.itemIds.length>=1&&a.itemIds.length<=MAX_ITEMS&&new Set(a.itemIds).size===a.itemIds.length
    &&a.itemIds.every(id=>uuid(id)&&s.items.some(item=>item.kind==="text"&&item.id===id&&item.groupId!==a.groupId)))
    return {kind:"moveItems",itemIds:a.itemIds,groupId:a.groupId};
  if(tool==="draft_create_group"&&exact(a,["name"])&&name(a.name))return {kind:"createGroup",name:a.name};
  if(tool==="draft_rename_group"&&exact(a,["groupId","name"])&&shared(a.groupId)&&name(a.name))return {kind:"renameGroup",groupId:a.groupId,name:a.name};
  if(tool==="draft_category_rule"&&exact(a,["groupId","name","pattern"])&&shared(a.groupId)&&name(a.name)&&bounded(a.pattern,512))return {kind:"categoryRule",groupId:a.groupId,name:a.name,pattern:a.pattern};
  if(tool==="draft_theme"&&exact(a,["name","css"])&&name(a.name)&&bounded(a.css,4096))return {kind:"theme",name:a.name,css:a.css};
  if(tool==="draft_extension_pack"&&exact(a,["manifest"])&&record(a.manifest)){
    const manifest=validatePack(a.manifest,{appVersion:s.appVersion});
    if(Buffer.byteLength(JSON.stringify(manifest),"utf8")<=32*1024)return {kind:"extensionPack",manifest};
    return null;
  }
  if(tool==="draft_plugin"&&exact(a,["name","version","kind","description"])&&name(a.name)
    &&typeof a.version==="string"&&/^\d{1,6}\.\d{1,6}\.\d{1,6}$/.test(a.version)
    &&["theme","categoryRules","textTransform","workflow"].includes(a.kind)&&bounded(a.description,512))
    return {kind:"plugin",name:a.name,version:a.version,pluginKind:a.kind,description:a.description};
  return null;
}
function handle(line){
  let q;try{q=JSON.parse(decoder.decode(line));}catch{return error(null,-32700,"Invalid JSON");}
  if(!record(q)||q.jsonrpc!=="2.0"||typeof q.method!=="string")return error(null,-32600,"Invalid request");
  const {id,method,params}=q;
  if(id===undefined){if(method==="notifications/initialized"&&phase==="negotiated")phase="ready";return;}
  if(!["string","number"].includes(typeof id))return error(null,-32600,"Invalid id");
  if(method==="ping")return result(id,{});
  if(method==="initialize"){
    if(phase!=="initial"||!record(params)||typeof params.protocolVersion!=="string")return error(id,-32602,"Invalid initialization");
    phase="negotiated";return result(id,{protocolVersion:VERSIONS.includes(params.protocolVersion)?params.protocolVersion:VERSIONS[0],capabilities:{tools:{listChanged:false}},serverInfo:{name:"pasteatlas-collaboration",version:"0.4.0"}});
  }
  if(phase!=="ready")return error(id,-32000,"MCP session not initialized");
  if(method==="tools/list")return result(id,{tools:Object.entries(fields).map(([name,[description,inputSchema]])=>({name,description,inputSchema,annotations:{readOnlyHint:name.startsWith("list_")||name==="search_shared_items"||name==="preview_extension_pack",destructiveHint:false,idempotentHint:name.startsWith("list_")||name==="search_shared_items"||name==="preview_extension_pack",openWorldHint:false}}))});
  if(method!=="tools/call")return error(id,-32601,"Method not supported");
  if(!record(params)||!Object.hasOwn(fields,params.name))return error(id,-32602,"Unknown tool");
  const a=params.arguments??{};
  try{
    const s=share();
    if(params.name==="list_shared_groups")return exact(a,[])?content(id,s.groups):deny(id);
    if(params.name==="list_shared_items")return exact(a,[])?content(id,s.items):deny(id);
    if(params.name==="search_shared_items"){
      if(!exact(a,["query"])||!bounded(a.query,128))return deny(id);
      const query=a.query.toLowerCase();
      return content(id,s.items.filter(item=>item.text.toLowerCase().includes(query)));
    }
    if(params.name==="preview_extension_pack"){
      if(!exact(a,["manifest","fixture"])||!record(a.manifest)||!record(a.fixture))return deny(id);
      return content(id,dryRunPack(a.manifest,a.fixture,{appVersion:s.appVersion}));
    }
    const action=proposal(params.name,a,s);if(!action)return deny(id);
    // Recheck live consent, then create exclusive slot; stale grant is rejected by app on review.
    if(share().grantId!==s.grantId)return deny(id);
    const p={format:"pasteatlas.mcp-proposal.v1",id:randomUUID(),grantId:s.grantId,createdAt:Date.now(),action};
    writeFileSync(join(root(),"proposal.json"),JSON.stringify(p),{flag:"wx",mode:0o600});
    return content(id,{proposalId:p.id,status:"pending_owner_review"});
  }catch{return deny(id);}
}
let pending=Buffer.alloc(0),discard=false;
process.stdin.on("data",chunk=>{
  let start=0;
  while(start<chunk.length){
    const newline=chunk.indexOf(10,start),end=newline===-1?chunk.length:newline,len=end-start;
    if(!discard){
      if(pending.length+len>MAX){pending=Buffer.alloc(0);discard=true;error(null,-32600,"Request too large");}
      else pending=Buffer.concat([pending,chunk.subarray(start,end)]);
    }
    if(newline===-1)break;
    if(!discard&&pending.length)handle(pending);
    pending=Buffer.alloc(0);discard=false;start=end+1;
  }
});
