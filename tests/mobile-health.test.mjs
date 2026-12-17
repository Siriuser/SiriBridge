import assert from "node:assert/strict"
import { readFileSync } from "node:fs"
import { test } from "node:test"
import { runInNewContext } from "node:vm"

const source = readFileSync(new URL("../apps/desktop/src-tauri/mobile/check.js",import.meta.url),"utf8")
function fixture() {
  const elements = new Map()
  const cells = []
  const handlers = {}
  const requests = []
  const document = {
    hidden:false,
    createElement:()=>({setAttribute(){},removeAttribute(){}}),
    getElementById(id) {
      if(!elements.has(id))elements.set(id,{
        append:item=>cells.push(item),addEventListener:(key,cb)=>{handlers[key]=cb}
      })
      return elements.get(id)
    },
    addEventListener:(key,cb)=>{handlers[key]=cb}
  }
  runInNewContext(source,{
    document,AbortController,performance,
    setTimeout:(fn,ms)=>{
      assert.ok([4000,800].includes(ms))
      return setImmediate(fn)
    },clearTimeout:clearImmediate,
    fetch:async(url,options)=>{
      assert.match(url,/^\/health\?test=\d+-\d+$/)
      assert.equal(options.method,"GET")
      assert.equal(options.credentials,"omit")
      assert.equal(options.cache,"no-store")
      assert.equal(options.redirect,"error")
      requests.push(url)
      if (requests.length%5===0)
        return new Promise((_,reject)=>options.signal.addEventListener("abort",()=>reject(new Error("timeout"))))
      return {ok:true,json:async()=>({service:"SiriBridge",instance:"fixture"})}
    }
  })
  return {document,handlers,cells,requests,el:document.getElementById}
}

test("one stalled request per five is counted and the next check continues",async()=>{
  const {el,cells,handlers,requests}=fixture()
  handlers.click()
  for(let i=0;i<100 && el("count").textContent!=="30 / 30";i++)
    await new Promise(resolve=>setImmediate(resolve))
  assert.equal(requests.length,30)
  assert.equal(new Set(requests).size,30)
  assert.equal(el("ok").textContent,"24")
  assert.equal(cells.filter(c=>c.className==="late").length,6)
  assert.match(el("detail").textContent,/第 30 次超时/)
  assert.equal(el("switch").textContent,"重新检查")
})
test("a cancelled or hidden page cannot keep sending checks",async()=>{
  for(const hidden of [false,true]){
    const {document,handlers,requests,el}=fixture()
    handlers.click()
    if(hidden){document.hidden=true;handlers.visibilitychange()}
    else handlers.click()
    for(let i=0;i<5;i++)await new Promise(resolve=>setImmediate(resolve))
    assert.equal(requests.length,1)
    assert.equal(el("switch").textContent,"重新检查")
    assert.equal(el("count").textContent,"0 / 30")
  }
})
