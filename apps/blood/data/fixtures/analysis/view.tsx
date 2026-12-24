import type { ReactNode } from "react";

export function View({ rows }: { rows: Row[] }): ReactNode {
  const [open, setOpen] = useState<boolean>(false);
  return (
    <Panel onPress={() => setOpen(!open)} title={title("Rows")}>
      {rows.map((row) => <Line key={row.id}>{format(row)}</Line>)}
      <>text with fn() and function no() {"{}"} {/* call() */}</>
    </Panel>
  );
}

function Empty() { return null; }
export const Memo = memo(function Inner() { return <View rows={[]} />; });
