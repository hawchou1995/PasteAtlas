// Development-only visual fixture. No Tauri native IPC, real clipboard or external services.
import { mockIPC, mockWindows, mockConvertFileSrc } from "@tauri-apps/api/mocks";
import { emit } from "@tauri-apps/api/event";
if (!import.meta.env.DEV) throw new Error("Theme fixture is development-only");
const mode = new URLSearchParams(location.search).get("theme") === "dark" ? "dark" : "light";
window.__TAURI_OS_PLUGIN_INTERNALS__ = {platform:"windows",type:"windows",family:"windows",eol:"\\r\\n",version:"11",arch:"x86_64",locale:"zh-CN"};
mockWindows("clipboard");
mockConvertFileSrc("windows");
const settings = { general:{autoStart:false,runAsAdmin:false,trayIcon:true,dockIcon:false},
 appearance:{theme:mode,language:"zh-CN"}, shortcuts:{openClipboard:"Alt+C",openPreference:"Alt+X",winV:false},
 clipboard:{capture:{text:true,html:true,rtf:true,image:true,files:true,maxTextMb:10,maxImageMb:10,order:["files","image","html","rtf","text"]},
 content:{autoPaste:"doubleClickPaste",middleClick:"disabled",copyPlain:false,copyThenHideWindow:false,pastePlain:false,pasteFilesAsPath:false,showOriginalPreview:true,deleteConfirm:true,deleteFavoriteItems:false,deleteFavoriteConfirm:true,deletePinnedItems:false,deletePinnedConfirm:true,deleteFavoriteItemsOnlyInFavoriteGroup:true,autoFavorite:false,updateOnReuse:true,sort:"updatedAtDesc",itemActions:["paste","copy","star"],itemActionOrder:["paste","copy","star","delete"]},
 display:{textMaxLines:3,imageMaxHeight:64,fileMaxCount:3}, sensitive:{collectSecrets:false,redactSecrets:true},
 history:{retention:{value:30,unit:"days"},maxCount:1000,cleanupIntervalHours:24},search:{defaultFocus:false,clearOnHide:false},
 window:{position:"remember",scrollToTopOnOpen:false,selectRangeOnOpen:"preserve",selectCategoryOnOpen:"preserve",selectGroupOnOpen:"preserve",lightweightMode:false,idleDestroySeconds:60},
 preview:{hoverEnabled:false,hoverDelayMs:"ms500",spaceEnabled:true},feedback:{copySound:false},filters:{excludedAppIds:[]}},
 onboarding:{completed:true,lastStep:0,legacyImport:{checked:true,imported:false,importTypes:[],importedAt:null}},update:{autoCheck:false,frequency:"daily",includeBeta:false,includeNightly:false,lastCheckedAt:null,skippedVersion:null}};
const rows = [
 {text:"项目迭代计划 / Sprint 01\n本地历史 · 轻量主题 · 隐私优先",time:"09:41",isPinned:true,note:"初版里程碑"},
 {text:"cargo test --locked\npnpm build",time:"09:38"},
 {text:"https://example.com/docs/clipboard",time:"09:32",subKind:"url"},
 {text:"#F1CD52",time:"09:28",subKind:"color",colorPreview:"#F1CD52"},
 {text:"物料料号\t规格\t数量\nA-001\t120×80\t42",time:"09:17"},
 {text:"本地工作台 / Local workspace",time:"09:02"}
].map((row,i)=>({id:"fixture-"+(i+1),kind:"text",subKind:row.subKind??null,groupId:null,sourceAppId:null,content:row.text,contentHash:"fixture-"+i,summary:row.text,searchText:row.text,fileTypes:null,size:null,width:null,height:null,useCount:0,isFavorite:i===1,isPinned:!!row.isPinned,isSensitive:false,platform:"windows",note:row.note??null,createdAt:"2026-12-24T09:41:00+08:00",updatedAt:"2026-12-24T09:41:00+08:00",displayCreatedAt:row.time,colorPreview:row.colorPreview,availableActions:["paste","copy","toggleFavorite","togglePinned"]}));
mockIPC((cmd,payload)=>{
 if(cmd==="get_settings") return settings;
 if(cmd==="plugin:window|theme") return mode;
 if(cmd==="plugin:app|version") return "0.1.0";
 if(cmd==="list_clipboard_groups") return [];
 if(cmd==="list_clipboard_items"){
   const q=payload?.query??payload?.input??{};
   const matches=rows.filter(x=>(!q.keyword||x.summary.toLowerCase().includes(q.keyword.toLowerCase()))&&(!q.kind||x.kind===q.kind)&&(!q.favorite||x.isFavorite));
   return {list:matches.slice(q.offset??0,(q.offset??0)+(q.limit??30)),total:matches.length,hasMore:false};
 }
 if(cmd==="get_clipboard_item") return rows.find(x=>x.id===payload?.id)??rows[0];
 if(cmd==="get_clipboard_preview_state") return null;
 if(cmd==="plugin:window|scale_factor") return 1;
 if(cmd==="get_update_status") return {currentVersion:"0.1.0",update:null};
 return null;
},{shouldMockEvents:true});
await import("../src/main.tsx");
setTimeout(()=>{void emit("window://lifecycle",{label:"clipboard",phase:"visible",visible:true,generation:1,reason:"fixture"});void emit("window://visibility",{label:"clipboard",visible:true});},350);
