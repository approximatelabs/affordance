"use safe_text";
// The log chat with `"use safe_text"`, for tests/any_model.rs.
import { ModelContext } from "../../views/lib/model.tsx";
export default function Main({ log = [] }) {
  return <ModelContext log={log} strategy="unrolled"/>;
}
