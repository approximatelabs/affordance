// A chat whose pictures are sized by an ancestor's props (`Policy[mode]`), for tests/any_model.rs.
import { ModelContext } from "../../views/lib/model.tsx";
import "./policy_media.tss";
function Policy({ children }) {
  return children;
}
export default function Main({ log = [], mode = "long" }) {
  return <Policy mode={mode}><ModelContext log={log} strategy="unrolled"/></Policy>;
}
