// Converted from the chat template of MinimaLabs/KLM-1.6-Chat by tools/jinja2tsx.py. Regenerate it; do not edit.
import { J } from "../../common/jinja.tsx";

export default function Main(ctx) {
  const out = [];
  let think_0 = ctx["think"];
  let ns_0 = ctx["ns"];
  let rest_0 = ctx["rest"];
  let lines_0 = ctx["lines"];
  let flag_0 = ctx["flag"];
  let enable_thinking_0 = ctx["enable_thinking"];
  let messages_0 = ctx["messages"];
  let tools_0 = ctx["tools"] ?? null;
  let content_0 = ctx["content"];
  let add_generation_prompt_0 = ctx["add_generation_prompt"];
  think_0 = (J.t((enable_thinking_0 !== undefined)) ? enable_thinking_0 : true);
  ns_0 = J.call(J.namespace, J.kw({"system": "", "last_user": J.neg(1)}));
  if (J.t(((v) => J.t(v) ? (J.eq(J.item(J.item(messages_0, 0), "role"), "system")) : v)(messages_0))) {
    J.setattr(ns_0, "system", J.item(J.item(messages_0, 0), "content"));
    rest_0 = J.slice(messages_0, 1, undefined, undefined);
  } else {
    rest_0 = messages_0;
  }
  if (J.t(tools_0)) {
    lines_0 = J.call(J.namespace, J.kw({"text": "You can use these tools:"}));
    {
      let _items1 = J.iter(tools_0);
      const _loop1 = J.loop(_items1);
      for (let _i1 = 0; _i1 < _items1.length; _i1++) {
        _loop1.index0 = _i1; const _it1 = _items1[_i1]; let tool_1 = _it1;
        J.setattr(lines_0, "text", J.add(J.add(J.attr(lines_0, "text"), "\n"), J.filter("tojson", (J.t((J.item(tool_1, "function") !== undefined)) ? J.item(tool_1, "function") : tool_1))));
      }
    }
    J.setattr(lines_0, "text", J.add(J.attr(lines_0, "text"), "\n\nTo use one, write <tool_call>{\"name\": \"<tool name>\", \"arguments\": {...}}</tool_call> and stop. The result comes back in a tool message."));
    J.setattr(ns_0, "system", (J.t(J.attr(ns_0, "system")) ? J.add(J.add(J.attr(ns_0, "system"), "\n\n"), J.attr(lines_0, "text")) : J.attr(lines_0, "text")));
  }
  flag_0 = (J.t(think_0) ? "/think" : "/no_think");
  J.setattr(ns_0, "system", (J.t(J.attr(ns_0, "system")) ? J.add(J.add(J.call(J.attr(J.attr(ns_0, "system"), "rstrip")), "\n\n"), flag_0) : flag_0));
  out.push(J.str(J.add(J.add("<|im_start|>system\n", J.attr(ns_0, "system")), "<|im_end|>\n")));
  {
    let _items2 = J.iter(rest_0);
    const _loop2 = J.loop(_items2);
    for (let _i2 = 0; _i2 < _items2.length; _i2++) {
      _loop2.index0 = _i2; const _it2 = _items2[_i2]; let m_2 = _it2;
      if (J.t((J.eq(J.item(m_2, "role"), "user")))) {
        J.setattr(ns_0, "last_user", J.attr(_loop2, "index0"));
      }
    }
  }
  {
    let _items3 = J.iter(rest_0);
    const _loop3 = J.loop(_items3);
    for (let _i3 = 0; _i3 < _items3.length; _i3++) {
      _loop3.index0 = _i3; const _it3 = _items3[_i3]; let m_3 = _it3;
      let content_4 = content_0;
      content_4 = J.item(m_3, "content");
      if (J.t(((v) => J.t(v) ? (J.has("</think>", content_4)) : v)(((v) => J.t(v) ? J.call(J.attr(content_4, "startswith"), "<think>") : v)(((v) => J.t(v) ? (J.lt(J.attr(_loop3, "index0"), J.attr(ns_0, "last_user"))) : v)((J.eq(J.item(m_3, "role"), "assistant"))))))) {
        content_4 = J.filter("trim", J.item(J.call(J.attr(content_4, "split"), "</think>", 1), 1));
      }
      out.push(J.str(J.add(J.add(J.add(J.add("<|im_start|>", J.item(m_3, "role")), "\n"), content_4), "<|im_end|>\n")));
    }
  }
  if (J.t(add_generation_prompt_0)) {
    out.push(J.str(J.add("<|im_start|>assistant\n", (J.t(think_0) ? "<think>\n" : "<think>\n\n</think>\n\n"))));
  }
  return out.join("");
}
