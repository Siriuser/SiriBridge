"use strict"
;(() => {
  const total = 30
  const el = id => document.getElementById(id)
  const button = el("switch")
  const cells = Array.from({length: total}, (_, i) => {
    const item = document.createElement("span")
    item.textContent = String(i + 1)
    el("samples").append(item)
    return item
  })
  let current
  function display(results) {
    const times = results.filter(v => typeof v === "number").sort((a,b) => a-b)
    const n = times.length
    const middle = Math.floor(n/2)
    const median = n%2 ? times[middle] : Math.round((times[middle-1]+times[middle])/2)
    el("count").textContent = results.length+" / "+total
    el("ok").textContent = String(n)
    el("median").textContent = n ? median+" ms" : "—"
    el("slowest").textContent = n ? times[n-1]+" ms" : "—"
    const problems = []
    results.forEach((v,i) => {
      if (typeof v !== "number") problems.push("第 "+(i+1)+" 次"+v)
    })
    el("detail").textContent = problems.join("，")
  }
  function finish(message) {
    const run = current
    if (!run) return
    current = null
    run.controller?.abort()
    clearTimeout(run.pause)
    cells.forEach(item => { if (item.className === "active") item.className = "" })
    el("state").textContent = message
    button.className = ""
    button.textContent = "重新检查"
  }
  async function sample(run) {
    const index = run.results.length
    const item = cells[index]
    item.className = "active"
    const controller = run.controller = new AbortController()
    const start = performance.now()
    const timer = setTimeout(() => controller.abort(), 4000)
    let result
    try {
      const response = await fetch("/health?test="+Date.now()+"-"+index, {
        method:"GET", cache:"no-store", redirect:"error", credentials:"omit",
        referrerPolicy:"no-referrer", signal:controller.signal
      })
      if (!response.ok) result = " HTTP "+response.status
      else {
        const body = await response.json()
        if (body.service !== "SiriBridge" || typeof body.instance !== "string" || !body.instance)
          result = "响应异常"
        else if (run.instance && run.instance !== body.instance) result = "服务实例改变"
        else {
          run.instance = body.instance
          result = Math.round(performance.now()-start)
        }
      }
    } catch (err) {
      result = controller.signal.aborted ? "超时" : "连接失败"
    } finally {
      clearTimeout(timer)
    }
    if (current !== run) return
    const good = typeof result === "number"
    item.className = good ? "ok" : result === "超时" ? "late" : "failed"
    item.setAttribute("aria-label","第 "+(index+1)+" 次"+(good ? "成功，"+result+" 毫秒" : result))
    run.results.push(result)
    display(run.results)
    if (run.results.length === total) {
      const errors = run.results.filter(v => typeof v !== "number").length
      finish(errors ? "完成，有 "+errors+" 次异常" : "全部通过")
    } else {
      run.pause = setTimeout(() => sample(run),800)
    }
  }
  button.addEventListener("click",() => {
    if (current) return finish("检查已停止")
    current = {results:[]}
    display(current.results)
    cells.forEach(item => { item.className = ""; item.removeAttribute("aria-label") })
    el("state").textContent = "正在检查"
    button.className = "running"
    button.textContent = "停止检查"
    sample(current)
  })
  document.addEventListener("visibilitychange", () => {
    if (document.hidden) finish("已停止，请保持前台")
  })
})()
