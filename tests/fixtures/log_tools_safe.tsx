"use safe_text";
// The log chat with one tool, `shell`, whose description ends with the first message's text, for
// tests/any_model.rs.
import { ModelContext } from "../../views/lib/model.tsx";
export default function Main({ log = [] }) {
  const said = typeof log[0]?.content === "string" ? log[0].content : "";
  return <ModelContext log={log} strategy="unrolled">
    <aff label="shell" description={"Run a command. " + said} onChange={({ command }) => ({})}>{""}</aff>
  </ModelContext>;
}
