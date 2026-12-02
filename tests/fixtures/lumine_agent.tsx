// A small Lumine 2 agent for tests/lumine.rs. The model sees the task, then answers each
// observation with one action, writing a thought first when it wants. The app records each
// action, and the action's outcome is the next observation (a game would send a screenshot; here
// it is a line of text). Lumine reads only observations and its own replies, so the log's action
// records are left out of its prompt.
import { ModelContext } from "../../views/lib/model.tsx";
import { useLog } from "../../views/lib/log.tsx";
import { useLoop } from "../../views/lib/loop.tsx";
import { Tool } from "../../views/lib/tool.tsx";

export default function Main({ task }) {
  const log = useLog();
  const [taken, setTaken] = useState([], "taken");
  useLoop(log);
  /** Move the mouse and hold keys for one step. */
  function action({ dx, dy, wheel, keys }: { dx: number, dy: number, wheel: number, keys: string[][] }) {
    setTaken(t => [...t, {dx, dy, wheel, keys}]);
    log.append({kind: "input", content: `frame ${taken.length + 1}`});
    return "done";
  }
  const seen = log.records.filter(r => r.kind !== "action");
  return <ModelContext strategy="unrolled" log={[{kind: "input", content: task}, ...seen]}>
    <Tool fn={action}/>
  </ModelContext>;
}
