(function(){
"use strict";
var root=document.documentElement,secs=[].slice.call(document.querySelectorAll(".chapter")),q=document.getElementById("q"),hits=document.getElementById("hits"),tree=document.getElementById("tree");
if(!secs.length)return;
root.classList.add("js");
if(matchMedia("(max-width:900px)").matches)document.querySelector(".toc details").open=false;
function show(){
  var id=decodeURIComponent(location.hash.slice(1)),at=id&&document.getElementById(id),sec=at&&at.closest(".chapter")||secs[0];
  secs.forEach(function(s){s.hidden=s!==sec});
  [].forEach.call(tree.querySelectorAll("a[data-ch]"),function(a){
    var on="ch-"+a.dataset.ch===sec.id;a.classList.toggle("on",on);a.parentNode.classList.toggle("open",on);
  });
  if(at&&at!==sec)at.scrollIntoView();else if(id)window.scrollTo(0,0);
}
addEventListener("hashchange",show);show();
var index=[];
secs.forEach(function(sec){
  var cur=null,h1=sec.querySelector("h1").textContent;
  function open(id,title){cur={id:id,title:title,ch:h1,text:""};index.push(cur)}
  open(sec.id,h1);
  [].forEach.call(sec.children,function(e){
    if(/^H[23]$/.test(e.tagName))open(e.id,e.textContent);
    else if(e.tagName!=="H1"&&e.tagName!=="NAV")cur.text+=" "+e.textContent;
  });
});
function norm(s){return s.normalize("NFKC").toLowerCase()}
index.forEach(function(x){x.t=norm(x.title);x.b=norm(x.text)});
q.addEventListener("input",function(){
  var words=norm(q.value).split(/\s+/).filter(Boolean);
  hits.hidden=tree.hidden=false;hits.textContent="";
  if(!words.length){hits.hidden=true;return}
  tree.hidden=true;
  var out=index.map(function(x){
    var n=0;
    for(var i=0;i<words.length;i++){var w=words[i];if(x.t.indexOf(w)>=0)n+=10;else if(x.b.indexOf(w)>=0)n+=1;else return null}
    return [n,x];
  }).filter(Boolean).sort(function(a,b){return b[0]-a[0]}).slice(0,30);
  if(!out.length){var none=document.createElement("li");none.textContent=hits.dataset.none;none.style.padding="6px 10px";hits.appendChild(none);return}
  out.forEach(function(r){
    var x=r[1],li=document.createElement("li"),a=document.createElement("a"),s=document.createElement("small");
    a.href="#"+x.id;a.textContent=x.title;
    var k=x.b.indexOf(words[0]);
    s.textContent=(x.title===x.ch?"":x.ch+"　")+(k>=0?"…"+x.text.replace(/\s+/g," ").trim().slice(Math.max(0,k-12),k+40)+"…":"");
    a.appendChild(s);li.appendChild(a);hits.appendChild(li);
  });
});
q.addEventListener("keydown",function(e){if(e.key==="Escape"){q.value="";q.dispatchEvent(new Event("input"))}});
hits.addEventListener("click",function(e){if(e.target.closest("a")){q.value="";q.dispatchEvent(new Event("input"))}});
})();
