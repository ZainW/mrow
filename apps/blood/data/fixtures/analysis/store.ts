// A made-up store: declarations, overloads, methods and calls in TypeScript.
export function load(id: string): Promise<Row>;
export function load(id: number): Promise<Row>;
export async function load(id: unknown): Promise<Row> {
  const rows = await api.get<Row[]>(`/rows/${encode(String(id))}`);
  return rows.find((r) => match(r, id))!;
}

declare function ambient(x: number): void;

export default function* walk<T>(tree: Tree<T>): Generator<T> {
  yield* tree.children.flatMap((c) => [...walk(c)]);
}

abstract class Store<T extends object> extends Base(Mixin) {
  static #count = 0;
  constructor(private readonly rows: T[]) { super(); }
  get size(): number { return this.rows.length; }
  set size(n: number) { resize.call(this, n); }
  async *["computed"]() { yield 1; }
  #secret(): void { this.#reveal?.(); }
  abstract missing(): void;
  arrow = () => bound();
  "quoted name"() { quoted(); }
  42() { return numbered(); }
}

namespace Inner { export function hidden() { return new Date(now()); } }
const typed = <T,>(x: T) => cast<T>(x as T);
const expression = function named() { return tagged`text ${call()}`; };
import("lazy").then(done);
items?.[0]?.(1);
if (a < b) { compare(a, b); } else { ({ short() { method(); } }); }
