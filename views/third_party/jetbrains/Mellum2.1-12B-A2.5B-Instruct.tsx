// Converted from the chat template of JetBrains/Mellum2.1-12B-A2.5B-Instruct by tools/jinja2tsx.py. Regenerate it; do not edit.
import { J } from "../../common/jinja.tsx";

export default function Main(ctx) {
  const out = [];
  let normalize_content_0 = ctx["normalize_content"];
  let ns_c_0 = ctx["ns_c"];
  let tools_0 = ctx["tools"] ?? null;
  let messages_0 = ctx["messages"];
  let content_0 = ctx["content"];
  let add_generation_prompt_0 = ctx["add_generation_prompt"];
  normalize_content_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_2 = k.caller;
    let content_1 = p.length > 0 ? p[0] : "content" in k ? k["content"] : undefined;
    let ns_c_3 = ns_c_0;
    if (J.t(J.test("string", content_1))) {
      out.push(J.str(content_1));
    } else if (J.t(((v) => J.t(v) ? !J.t(J.test("mapping", content_1)) : v)(J.test("iterable", content_1)))) {
      ns_c_3 = J.call(J.namespace, J.kw({"text": ""}));
      {
        let _items1 = J.iter(content_1);
        const _loop1 = J.loop(_items1);
        for (let _i1 = 0; _i1 < _items1.length; _i1++) {
          _loop1.index0 = _i1; const _it1 = _items1[_i1]; let part_4 = _it1;
          if (J.t(J.test("mapping", part_4))) {
            if (J.t((J.eq(J.attr(part_4, "type"), "text")))) {
              J.setattr(ns_c_3, "text", J.add(J.attr(ns_c_3, "text"), ((v) => J.t(v) ? v : "")(J.attr(part_4, "text"))));
            } else if (J.t(((v) => J.t(v) ? (J.eq(J.attr(J.attr(part_4, "output"), "type"), "text")) : v)(((v) => J.t(v) ? J.test("mapping", J.attr(part_4, "output")) : v)((J.eq(J.attr(part_4, "type"), "tool-result")))))) {
              J.setattr(ns_c_3, "text", J.add(J.attr(ns_c_3, "text"), ((v) => J.t(v) ? v : "")(J.attr(J.attr(part_4, "output"), "value"))));
            }
          }
        }
      }
      out.push(J.str(J.attr(ns_c_3, "text")));
    }
    return out.join("");
  };
  if (J.t(tools_0)) {
    out.push(J.str("<|im_start|>system\n"));
    if (J.t((J.eq(J.attr(J.item(messages_0, 0), "role"), "system")))) {
      out.push(J.str(J.add(J.call(normalize_content_0, J.attr(J.item(messages_0, 0), "content")), "\n\n")));
    }
    out.push(J.str("# Tools\n\nYou may call one or more functions to assist with the user query.\n\nYou are provided with function signatures within <tools></tools> XML tags:\n<tools>"));
    {
      let _items2 = J.iter(tools_0);
      const _loop2 = J.loop(_items2);
      for (let _i2 = 0; _i2 < _items2.length; _i2++) {
        _loop2.index0 = _i2; const _it2 = _items2[_i2]; let tool_5 = _it2;
        out.push(J.str("\n"), J.str(J.filter("tojson", tool_5)));
      }
    }
    out.push(J.str("\n</tools>\n\nFor each function call, return a json object with function name and arguments within <tool_call></tool_call> XML tags:\n<tool_call>\n{\"name\": <function-name>, \"arguments\": <args-json-object>}\n</tool_call><|im_end|>\n"));
  } else {
    if (J.t((J.eq(J.attr(J.item(messages_0, 0), "role"), "system")))) {
      out.push(J.str(J.add(J.add("<|im_start|>system\n", J.call(normalize_content_0, J.attr(J.item(messages_0, 0), "content"))), "<|im_end|>\n")));
    }
  }
  {
    let _items3 = J.iter(messages_0);
    const _loop3 = J.loop(_items3);
    for (let _i3 = 0; _i3 < _items3.length; _i3++) {
      _loop3.index0 = _i3; const _it3 = _items3[_i3]; let message_6 = _it3;
      let content_7 = content_0;
      content_7 = J.call(normalize_content_0, J.attr(message_6, "content"));
      if (J.t(((v) => J.t(v) ? v : ((v) => J.t(v) ? !J.t(J.attr(_loop3, "first")) : v)((J.eq(J.attr(message_6, "role"), "system"))))((J.eq(J.attr(message_6, "role"), "user"))))) {
        out.push(J.str(J.add(J.add(J.add(J.add(J.add("<|im_start|>", J.attr(message_6, "role")), "\n"), content_7), "<|im_end|>"), "\n")));
      } else if (J.t((J.eq(J.attr(message_6, "role"), "assistant")))) {
        if (J.t((J.has("</think>", content_7)))) {
          content_7 = J.call(J.attr(J.item(J.call(J.attr(content_7, "split"), "</think>"), J.neg(1)), "lstrip"), "\n");
        }
        out.push(J.str(J.add(J.add(J.add("<|im_start|>", J.attr(message_6, "role")), "\n"), content_7)));
        if (J.t(J.attr(message_6, "tool_calls"))) {
          {
            let _items4 = J.iter(J.attr(message_6, "tool_calls"));
            const _loop4 = J.loop(_items4);
            for (let _i4 = 0; _i4 < _items4.length; _i4++) {
              _loop4.index0 = _i4; const _it4 = _items4[_i4]; let tool_call_8 = _it4;
              if (J.t(((v) => J.t(v) ? v : !J.t(J.attr(_loop4, "first")))(((v) => J.t(v) ? content_7 : v)(J.attr(_loop4, "first"))))) {
                out.push(J.str("\n"));
              }
              if (J.t(J.attr(tool_call_8, "function"))) {
                tool_call_8 = J.attr(tool_call_8, "function");
              }
              out.push(J.str("<tool_call>\n{\"name\": \""), J.str(J.attr(tool_call_8, "name")), J.str("\", \"arguments\": "));
              if (J.t(J.test("string", J.attr(tool_call_8, "arguments")))) {
                out.push(J.str(J.attr(tool_call_8, "arguments")));
              } else {
                out.push(J.str(J.filter("tojson", J.attr(tool_call_8, "arguments"))));
              }
              out.push(J.str("}\n</tool_call>"));
            }
          }
        }
        out.push(J.str("<|im_end|>\n"));
      } else if (J.t((J.eq(J.attr(message_6, "role"), "tool")))) {
        if (J.t(((v) => J.t(v) ? v : (!J.eq(J.attr(J.item(messages_0, J.sub(J.attr(_loop3, "index0"), 1)), "role"), "tool")))(J.attr(_loop3, "first")))) {
          out.push(J.str("<|im_start|>user"));
        }
        out.push(J.str("\n<tool_response>\n"), J.str(content_7), J.str("\n</tool_response>"));
        if (J.t(((v) => J.t(v) ? v : (!J.eq(J.attr(J.item(messages_0, J.add(J.attr(_loop3, "index0"), 1)), "role"), "tool")))(J.attr(_loop3, "last")))) {
          out.push(J.str("<|im_end|>\n"));
        }
      }
    }
  }
  if (J.t(add_generation_prompt_0)) {
    out.push(J.str("<|im_start|>assistant\n"));
  }
  return out.join("");
}
