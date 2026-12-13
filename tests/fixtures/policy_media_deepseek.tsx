// The DeepSeek V4.1 app whose pictures are sized by an ancestor's props (`Policy[mode]`), for
// tests/any_model.rs.
import { TurnStrategy } from "../../views/strategies/turn_strategy.tsx";
import { DeepSeekV41App } from "../../views/template_apps/deepseek_v41.tsx";
import "./policy_media.tss";
function Policy({ children }) {
  return children;
}
export default function Main({ log = [], mode = "long" }) {
  return <Policy mode={mode}><DeepSeekV41App><TurnStrategy strategy="unrolled" log={log}/></DeepSeekV41App></Policy>;
}
