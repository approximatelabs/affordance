// Converted from the chat template of webbrain-one/WebBrain-RingLoop-16B-A1.4B by tools/jinja2tsx.py. Regenerate it; do not edit.
import { J } from "../../common/jinja.tsx";

export default function Main(ctx) {
  const out = [];
  let messages_0 = ctx["messages"];
  let role_0 = ctx["role"];
  let add_generation_prompt_0 = ctx["add_generation_prompt"];
  {
    let _items1 = J.iter(messages_0);
    const _loop1 = J.loop(_items1);
    for (let _i1 = 0; _i1 < _items1.length; _i1++) {
      _loop1.index0 = _i1; const _it1 = _items1[_i1]; let message_1 = _it1;
      let role_2 = role_0;
      role_2 = J.filter("lower", J.item(message_1, "role"));
      if (J.t((J.eq(role_2, "user")))) {
        role_2 = "HUMAN";
      }
      role_2 = J.filter("upper", role_2);
      out.push(J.str(J.add(J.add(J.add("<role>", role_2), "</role>"), J.item(message_1, "content"))));
    }
  }
  if (J.t(add_generation_prompt_0)) {
    out.push(J.str("<role>ASSISTANT</role><think>\n"));
  }
  return out.join("");
}
