use super::table::Document;
use serde::Serialize;
pub(super) fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}
pub(super) fn render<T: Serialize + ?Sized>(value: &T, d: &Document, kind: &str) -> String {
    // JSON lives in a non-executable data block. Escape HTML parser delimiters,
    // including closing-script sequences, before embedding it.
    let data = serde_json::to_string(value)
        .expect("HTML data")
        .replace('&', "\\u0026")
        .replace('<', "\\u003c")
        .replace('>', "\\u003e");
    let mut out = format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>{}</title><style>{}</style></head><body><main><h1>{}</h1>",
        escape(&d.title),
        CSS,
        escape(&d.title)
    );
    for note in &d.notes {
        out.push_str(&format!("<p>{}</p>", escape(note)));
    }
    if kind == "scan" || kind == "tree" {
        out.push_str("<nav id=\"crumbs\" aria-label=\"Directory\"></nav><svg id=\"viz\" viewBox=\"0 0 1000 440\" role=\"img\" aria-label=\"Code treemap; select directories to zoom\"></svg><p id=\"tip\" aria-live=\"polite\"></p>");
    }
    if kind == "history" {
        out.push_str("<svg id=\"trend\" viewBox=\"0 0 1000 340\" role=\"img\" aria-label=\"Code, comment and blank lines over time\"></svg><p>Code <span style=\"color:#4e9eea\">●</span> · Comment <span style=\"color:#e6aa43\">●</span> · Blank <span style=\"color:#58b78a\">●</span></p>");
    }
    for t in &d.tables {
        out.push_str(&format!(
            "<h2>{}</h2><div class=\"scroll\"><table><thead><tr>",
            escape(&t.title)
        ));
        for h in &t.headers {
            out.push_str(&format!(
                "<th scope=\"col\"><button type=\"button\">{}</button></th>",
                escape(h)
            ));
        }
        out.push_str("</tr></thead><tbody>");
        for row in &t.rows {
            out.push_str("<tr>");
            for c in row {
                out.push_str(&format!("<td>{}</td>", escape(c)));
            }
            out.push_str("</tr>");
        }
        out.push_str("</tbody></table></div>");
    }
    for line in &d.tail {
        out.push_str(&format!("<pre>{}</pre>", escape(line)));
    }
    out.push_str(&format!("</main><script id=\"data\" type=\"application/json\">{data}</script><script>{JS}</script></body></html>"));
    out
}
const CSS: &str = r#":root{color-scheme:light dark;font:15px system-ui;background:#f8fafc;color:#182535}body{margin:0}main{max-width:1200px;margin:auto;padding:30px}h1{font-size:26px}h2{font-size:19px}table{border-collapse:collapse;width:100%;font-variant-numeric:tabular-nums}th,td{text-align:left;padding:10px;border-bottom:1px solid #8996a544}th button{font:inherit;color:inherit;background:none;border:0;cursor:pointer}svg{width:100%;background:#8996a511;border-radius:8px}svg text{font:13px system-ui;pointer-events:none}nav button{margin:8px 5px;padding:7px;cursor:pointer}.scroll{overflow:auto}pre{white-space:pre-wrap}#tip{min-height:22px}rect:focus{stroke:currentColor;stroke-width:3}@media(prefers-color-scheme:dark){:root{background:#111822;color:#e1e8f0}}"#;
const JS: &str = r#"'use strict';
const data=JSON.parse(document.getElementById('data').textContent),NS='http://www.w3.org/2000/svg';
function el(tag,attrs,parent,text){const n=document.createElementNS(NS,tag);for(const [k,v] of Object.entries(attrs))n.setAttribute(k,v);if(text!==undefined)n.textContent=text;parent.appendChild(n);return n}
for(const table of document.querySelectorAll('table'))for(const [i,th]of [...table.querySelectorAll('th')].entries()){let asc=true;th.querySelector('button').onclick=()=>{const body=table.tBodies[0],rows=[...body.rows];rows.sort((a,b)=>{let x=a.cells[i].textContent,y=b.cells[i].textContent;const nx=Number(x.replace('≈','')),ny=Number(y.replace('≈',''));return(asc?1:-1)*(x.trim()&&y.trim()&&Number.isFinite(nx)&&Number.isFinite(ny)?nx-ny:x.localeCompare(y))});rows.forEach(r=>body.appendChild(r));asc=!asc;th.setAttribute('aria-sort',asc?'descending':'ascending')}}
const svg=document.getElementById('viz');
if(svg){
const metric=n=>n.counts?.code||n.tokens||n.files||1;
function fromFiles(files){const root={name:'All files',children:[],counts:{code:0}};for(const f of files){let n=root;const parts=f.path.split('/');parts.forEach((part,i)=>{let c=n.children.find(c=>c.name===part);if(!c){c=i===parts.length-1?{...f,name:part,children:[]}:{name:part,children:[],counts:{code:0,comment:0,blank:0},files:0,tokens:0};n.children.push(c)}n=c})}function sum(n){if(n.children.length){n.files=0;n.tokens=0;n.counts={code:0,comment:0,blank:0};n.children.forEach(c=>{sum(c);n.files+=c.files||1;n.tokens+=c.tokens||0;for(const k of ['code','comment','blank'])n.counts[k]+=c.counts?.[k]||0})}}sum(root);return root}
const root=data.tree|| (data.name&&data.counts?data: data.by_file?.length?fromFiles(data.by_file):{name:'Languages',children:(data.languages||[]).map(l=>({...l,name:l.language}))});let stack=[root];
function color(n){const lang=n.language||n.top_languages?.[0]?.[0]||n.name;let hash=0;for(const c of lang)hash=(hash*31+c.charCodeAt(0))|0;return `hsl(${Math.abs(hash)%360} 48% 48%)`}
function draw(){svg.replaceChildren();const nav=document.getElementById('crumbs');nav.replaceChildren();stack.forEach((n,i)=>{const b=document.createElement('button');b.textContent=n.name;b.onclick=()=>{stack=stack.slice(0,i+1);draw()};nav.appendChild(b)});const current=stack.at(-1);
function layout(nodes,x,y,w,h,depth){const total=nodes.reduce((s,n)=>s+metric(n),0);let pos=0;for(const n of nodes){const share=metric(n)/total,vertical=w>=h,nw=vertical?w*share:w,nh=vertical?h:h*share,nx=x+(vertical?pos:0),ny=y+(vertical?0:pos);pos+=vertical?nw:nh;const group=el('g',{},svg);const rect=el('rect',{x:nx+1,y:ny+1,width:Math.max(0,nw-2),height:Math.max(0,nh-2),fill:color(n),tabindex:0,role:n.children?.length?'button':'img','aria-label':n.name},group);const info=`${n.path||n.name}: ${n.files||1} files · ${n.counts?.code||0} code · ${n.counts?.comment||0} comment · ${n.counts?.blank||0} blank · ${n.tokens||0} tokens`;el('title',{},rect,info);rect.onmouseenter=rect.onfocus=()=>document.getElementById('tip').textContent=info;if(n.children?.length){const zoom=()=>{stack.push(n);draw()};rect.onclick=zoom;rect.onkeydown=e=>{if(e.key==='Enter'||e.key===' '){e.preventDefault();zoom()}}}if(nw>80&&nh>25)el('text',{x:nx+8,y:ny+18,fill:'white'},group,n.name.length>Math.floor(nw/8)?n.name.slice(0,Math.max(1,Math.floor(nw/8)-2))+'…':n.name);if(n.children?.length&&nw>120&&nh>80&&depth<2)layout(n.children,nx+3,ny+25,nw-6,nh-28,depth+1)}}layout(current.children?.length?current.children:[current],0,0,1000,440,0)}draw()}
const chart=document.getElementById('trend');if(chart&&Array.isArray(data)&&data.length){const max=Math.max(1,...data.map(p=>['code','comment','blank'].reduce((s,k)=>s+(p.counts[k]||0),0)));el('line',{x1:55,y1:300,x2:980,y2:300,stroke:'currentColor'},chart);el('text',{x:2,y:25,fill:'currentColor'},chart,max+' lines');for(const [i,k]of ['code','comment','blank'].entries()){const points=data.map((p,j)=>`${55+j/Math.max(1,data.length-1)*925},${300-(p.counts[k]||0)/max*270}`).join(' ');el('polyline',{points,fill:'none',stroke:['#4e9eea','#e6aa43','#58b78a'][i],'stroke-width':3},chart)}el('text',{x:55,y:330,fill:'currentColor'},chart,data[0].date_iso.slice(0,10));el('text',{x:860,y:330,fill:'currentColor'},chart,data.at(-1).date_iso.slice(0,10))}
"#;
