// Converted from the chat template of deepgrove/maple-preview by tools/jinja2tsx.py. Regenerate it; do not edit.
import { J } from "../../common/jinja.tsx";

export default function Main(ctx) {
  const out = [];
  let tools_0 = ctx["tools"] ?? null;
  let messages_0 = ctx["messages"];
  let content_0 = ctx["content"];
  let reasoning_content_0 = ctx["reasoning_content"];
  let add_generation_prompt_0 = ctx["add_generation_prompt"];
  if (J.t(tools_0)) {
    out.push(J.str("<|im_start|>system\n"));
    if (J.t((J.eq(J.attr(J.item(messages_0, 0), "role"), "system")))) {
      out.push(J.str(J.add(J.attr(J.item(messages_0, 0), "content"), "\n\n")));
    }
    out.push(J.str("# Tools\n\nYou may call one or more functions to assist with the user query.\n\nYou are provided with function signatures within <tools></tools> XML tags:\n<tools>"));
    {
      let _items1 = J.iter(tools_0);
      const _loop1 = J.loop(_items1);
      for (let _i1 = 0; _i1 < _items1.length; _i1++) {
        _loop1.index0 = _i1; const _it1 = _items1[_i1]; let tool_1 = _it1;
        out.push(J.str("\n"), J.str(J.filter("tojson", tool_1)));
      }
    }
    out.push(J.str("\n</tools>\n\nFor each function call, return a json object with function name and arguments within <tool_call></tool_call> XML tags:\n<tool_call>\n{\"name\": <function-name>, \"arguments\": <args-json-object>}\n</tool_call><|im_end|>\n"));
  } else {
    if (J.t((J.eq(J.attr(J.item(messages_0, 0), "role"), "system")))) {
      out.push(J.str(J.add(J.add("<|im_start|>system\n", J.attr(J.item(messages_0, 0), "content")), "<|im_end|>\n")));
    }
  }
  {
    let _items2 = J.iter(messages_0);
    const _loop2 = J.loop(_items2);
    for (let _i2 = 0; _i2 < _items2.length; _i2++) {
      _loop2.index0 = _i2; const _it2 = _items2[_i2]; let message_2 = _it2;
      let content_3 = content_0;
      let reasoning_content_4 = reasoning_content_0;
      if (J.t(J.test("string", J.attr(message_2, "content")))) {
        content_3 = J.attr(message_2, "content");
      } else {
        content_3 = "";
      }
      if (J.t(((v) => J.t(v) ? v : ((v) => J.t(v) ? !J.t(J.attr(_loop2, "first")) : v)((J.eq(J.attr(message_2, "role"), "system"))))((J.eq(J.attr(message_2, "role"), "user"))))) {
        out.push(J.str(J.add(J.add(J.add(J.add("<|im_start|>", J.attr(message_2, "role")), "\n"), content_3), "<|im_end|>\n")));
      } else if (J.t((J.eq(J.attr(message_2, "role"), "assistant")))) {
        reasoning_content_4 = "";
        if (J.t(J.test("string", J.attr(message_2, "reasoning_content")))) {
          reasoning_content_4 = J.attr(message_2, "reasoning_content");
        } else if (J.t((J.has("</think>", content_3)))) {
          reasoning_content_4 = J.call(J.attr(J.item(J.call(J.attr(J.call(J.attr(J.item(J.call(J.attr(content_3, "split"), "</think>"), 0), "rstrip"), "\n"), "split"), "<think>"), J.neg(1)), "lstrip"), "\n");
          content_3 = J.call(J.attr(J.item(J.call(J.attr(content_3, "split"), "</think>"), J.neg(1)), "lstrip"), "\n");
        }
        if (J.t(reasoning_content_4)) {
          out.push(J.str(J.add(J.add(J.add(J.add(J.add("<|im_start|>", J.attr(message_2, "role")), "\n<think>\n"), J.call(J.attr(reasoning_content_4, "strip"), "\n")), "\n</think>\n\n"), J.call(J.attr(content_3, "lstrip"), "\n"))));
        } else {
          out.push(J.str(J.add(J.add(J.add("<|im_start|>", J.attr(message_2, "role")), "\n"), content_3)));
        }
        if (J.t(J.attr(message_2, "tool_calls"))) {
          {
            let _items3 = J.iter(J.attr(message_2, "tool_calls"));
            const _loop3 = J.loop(_items3);
            for (let _i3 = 0; _i3 < _items3.length; _i3++) {
              _loop3.index0 = _i3; const _it3 = _items3[_i3]; let tool_call_5 = _it3;
              if (J.t(((v) => J.t(v) ? v : !J.t(J.attr(_loop3, "first")))(((v) => J.t(v) ? content_3 : v)(J.attr(_loop3, "first"))))) {
                out.push(J.str("\n"));
              }
              if (J.t(J.attr(tool_call_5, "function"))) {
                tool_call_5 = J.attr(tool_call_5, "function");
              }
              out.push(J.str("<tool_call>\n{\"name\": \""), J.str(J.attr(tool_call_5, "name")), J.str("\", \"arguments\": "));
              if (J.t(J.test("string", J.attr(tool_call_5, "arguments")))) {
                out.push(J.str(J.attr(tool_call_5, "arguments")));
              } else {
                out.push(J.str(J.filter("tojson", J.attr(tool_call_5, "arguments"))));
              }
              out.push(J.str("}\n</tool_call>"));
            }
          }
        }
        out.push(J.str("<|im_end|>\n"));
      } else if (J.t((J.eq(J.attr(message_2, "role"), "tool")))) {
        if (J.t(((v) => J.t(v) ? v : (!J.eq(J.attr(J.item(messages_0, J.sub(J.attr(_loop2, "index0"), 1)), "role"), "tool")))(J.attr(_loop2, "first")))) {
          out.push(J.str("<|im_start|>user"));
        }
        out.push(J.str("\n<tool_response>\n"), J.str(content_3), J.str("\n</tool_response>"));
        if (J.t(((v) => J.t(v) ? v : (!J.eq(J.attr(J.item(messages_0, J.add(J.attr(_loop2, "index0"), 1)), "role"), "tool")))(J.attr(_loop2, "last")))) {
          out.push(J.str("<|im_end|>\n"));
        }
      }
    }
  }
  if (J.t(add_generation_prompt_0)) {
    out.push(J.str("<|im_start|>assistant\n<think>\n"));
  }
  return out.join("");
}
