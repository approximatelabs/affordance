// Converted from the chat template of microsoft/UserLM-2.0 by tools/jinja2tsx.py. Regenerate it; do not edit.
import { J } from "../../common/jinja.tsx";

export default function Main(ctx) {
  const out = [];
  let system_message_0 = ctx["system_message"];
  let messages_0 = ctx["messages"];
  let bos_token_0 = ctx["bos_token"];
  let add_generation_prompt_0 = ctx["add_generation_prompt"];
  out.push(J.str(bos_token_0));
  if (J.t((J.eq(J.item(J.item(messages_0, 0), "role"), "system")))) {
    system_message_0 = J.filter("trim", J.item(J.item(messages_0, 0), "content"));
    messages_0 = J.slice(messages_0, 1, undefined, undefined);
  } else {
    system_message_0 = "";
  }
  out.push(J.str("<|start_header_id|>system<|end_header_id|>\n\n"), J.str(system_message_0), J.str("<|eot_id|>"));
  {
    let _items1 = J.iter(messages_0);
    const _loop1 = J.loop(_items1);
    for (let _i1 = 0; _i1 < _items1.length; _i1++) {
      _loop1.index0 = _i1; const _it1 = _items1[_i1]; let message_1 = _it1;
      if (J.t(!J.t(((v) => J.t(v) ? v : (J.has("tool_calls", message_1)))(((v) => J.t(v) ? v : (J.eq(J.attr(message_1, "role"), "tool")))((J.eq(J.attr(message_1, "role"), "ipython"))))))) {
        if (J.t((J.eq(J.attr(message_1, "role"), "user")))) {
          out.push(J.str(J.add(J.add("<|start_header_id|>", J.item(message_1, "role")), "<|end_header_id|>\n\n")));
          {
            out.push(J.str(J.add(J.filter("trim", J.item(message_1, "content")), "<|eot_id|>")));
          }
        } else {
          out.push(J.str(J.add(J.add(J.add(J.add("<|start_header_id|>", J.item(message_1, "role")), "<|end_header_id|>\n\n"), J.filter("trim", J.item(message_1, "content"))), "<|eot_id|>")));
        }
      }
    }
  }
  if (J.t(add_generation_prompt_0)) {
    out.push(J.str("<|start_header_id|>user<|end_header_id|>\n\n"));
  }
  return out.join("");
}
