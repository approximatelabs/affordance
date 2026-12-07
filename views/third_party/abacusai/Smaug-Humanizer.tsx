// Converted from the chat template of abacusai/Smaug-Humanizer by tools/jinja2tsx.py. Regenerate it; do not edit.
import { J } from "../../common/jinja.tsx";

export default function Main(ctx) {
  const out = [];
  let bos_token_0 = ctx["bos_token"];
  let messages_0 = ctx["messages"];
  let add_generation_prompt_0 = ctx["add_generation_prompt"];
  out.push(J.str(bos_token_0));
  {
    let _items1 = J.iter(messages_0);
    const _loop1 = J.loop(_items1);
    for (let _i1 = 0; _i1 < _items1.length; _i1++) {
      _loop1.index0 = _i1; const _it1 = _items1[_i1]; let m_1 = _it1;
      out.push("<start_of_turn>", J.str((J.t((J.eq(J.item(m_1, "role"), "assistant"))) ? "model" : J.item(m_1, "role"))), "\n", J.str(J.filter("trim", J.item(m_1, "content"))), "<end_of_turn>\n");
    }
  }
  if (J.t(add_generation_prompt_0)) {
    out.push("<start_of_turn>model\n");
  }
  return out.join("");
}
