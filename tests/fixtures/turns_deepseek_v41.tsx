import { TurnStrategy } from "../../views/strategies/turn_strategy.tsx";
import { DeepSeekV41App } from "../../views/template_apps/deepseek_v41.tsx";
export default function Main({ log = [] }) {
  return <DeepSeekV41App drop_thinking={false}><TurnStrategy strategy="unrolled" log={log}/></DeepSeekV41App>;
}
