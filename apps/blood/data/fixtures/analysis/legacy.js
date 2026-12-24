// A made-up script, with what only JavaScript allows.
function outer() { function inner() { return inner(); } return inner; }
function* ids() { let n = 0; while (true) yield n++; }
async function* pages(url) { for await (const p of fetchAll(url)) yield p.json(); }
class Queue { static { init(); } push(x) { this.items.push(x); } static of() { return new this(); } async drain() { await flush() } }
const re = /function no\(\) { call(); }/g, text = "function no() { call(); }";
label: for (;;) { break label }
module.exports = { outer, run() { start(); }, get done() { return check() } };
$(".x").on("click", function () { $_call(this) });
x = a ? b() : c()
++d
