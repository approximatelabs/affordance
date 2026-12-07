// Converted from the chat template of ai-forever/OrbitLM-1.8B-Thinking by tools/jinja2tsx.py. Regenerate it; do not edit.
import { J } from "../../common/jinja.tsx";

export default function Main(ctx) {
  const out = [];
  let enable_thinking_0 = ctx["enable_thinking"];
  let ns_0 = ctx["ns"];
  let system_content_0 = ctx["system_content"];
  let tools_0 = ctx["tools"] ?? null;
  let messages_0 = ctx["messages"];
  let content_0 = ctx["content"];
  let reasoning_0 = ctx["reasoning"];
  let answer_0 = ctx["answer"];
  let call_0 = ctx["call"];
  let add_generation_prompt_0 = ctx["add_generation_prompt"];
  if (J.t(!J.t((enable_thinking_0 !== undefined)))) {
    enable_thinking_0 = true;
  }
  ns_0 = J.call(J.namespace, J.kw({"has_tools": false}));
  if (J.t(((v) => J.t(v) ? (J.gt(J.filter("length", tools_0), 0)) : v)(((v) => J.t(v) ? !J.t(J.test("string", tools_0)) : v)(((v) => J.t(v) ? !J.t(J.test("mapping", tools_0)) : v)(((v) => J.t(v) ? J.test("iterable", tools_0) : v)((tools_0 !== undefined))))))) {
    J.setattr(ns_0, "has_tools", true);
  }
  if (J.t(J.attr(ns_0, "has_tools"))) {
    out.push(J.str("<|im_start|>system\n"));
    if (J.t(((v) => J.t(v) ? (J.eq(J.attr(J.item(messages_0, 0), "role"), "system")) : v)(messages_0))) {
      system_content_0 = (J.t(J.test("string", J.attr(J.item(messages_0, 0), "content"))) ? J.attr(J.item(messages_0, 0), "content") : "");
      if (J.t(system_content_0)) {
        out.push(J.str(J.add(system_content_0, "\n\n")));
      }
    }
    out.push(J.str("# Tools\n\nYou may call one or more functions to assist with the user query.\n\nYou are provided with function signatures within <tools></tools> XML tags:\n<tools>"));
    {
      let _items1 = J.iter(tools_0);
      const _loop1 = J.loop(_items1);
      for (let _i1 = 0; _i1 < _items1.length; _i1++) {
        _loop1.index0 = _i1; const _it1 = _items1[_i1]; let tool_1 = _it1;
        out.push(J.str(J.add("\n", J.filter("tojson", tool_1))));
      }
    }
    out.push(J.str("\n</tools>\n\nFor each function call, return a json object with function name and arguments within <tool_call></tool_call> XML tags:\n<tool_call>\n{\"name\": <function-name>, \"arguments\": <args-json-object>}\n</tool_call><|im_end|>\n"));
  }
  {
    let _items2 = J.iter(messages_0);
    const _loop2 = J.loop(_items2);
    for (let _i2 = 0; _i2 < _items2.length; _i2++) {
      _loop2.index0 = _i2; const _it2 = _items2[_i2]; let message_2 = _it2;
      let content_3 = content_0;
      let reasoning_4 = reasoning_0;
      let answer_5 = answer_0;
      content_3 = (J.t(J.test("string", J.attr(message_2, "content"))) ? J.attr(message_2, "content") : "");
      if (J.t(((v) => J.t(v) ? (J.eq(J.attr(message_2, "role"), "system")) : v)(((v) => J.t(v) ? J.attr(_loop2, "first") : v)(J.attr(ns_0, "has_tools"))))) {
      } else if (J.t((J.eq(J.attr(message_2, "role"), "system")))) {
        out.push(J.str(J.add(J.add("<|im_start|>system\n", content_3), "<|im_end|>\n")));
      } else if (J.t((J.eq(J.attr(message_2, "role"), "user")))) {
        out.push(J.str(J.add(J.add("<|im_start|>user\n", content_3), "<|im_end|>\n")));
      } else if (J.t((J.eq(J.attr(message_2, "role"), "tool")))) {
        if (J.t(((v) => J.t(v) ? v : (!J.eq(J.attr(J.item(messages_0, J.sub(J.attr(_loop2, "index0"), 1)), "role"), "tool")))(J.attr(_loop2, "first")))) {
          out.push(J.str("<|im_start|>user"));
        }
        out.push(J.str(J.add(J.add("\n<tool_response>\n", content_3), "\n</tool_response>")));
        if (J.t(((v) => J.t(v) ? v : (!J.eq(J.attr(J.item(messages_0, J.add(J.attr(_loop2, "index0"), 1)), "role"), "tool")))(J.attr(_loop2, "last")))) {
          out.push(J.str("<|im_end|>\n"));
        }
      } else if (J.t((J.eq(J.attr(message_2, "role"), "assistant")))) {
        reasoning_4 = "";
        answer_5 = content_3;
        if (J.t(((v) => J.t(v) ? J.filter("trim", J.attr(message_2, "reasoning_content")) : v)(J.test("string", J.attr(message_2, "reasoning_content"))))) {
          reasoning_4 = J.filter("trim", J.attr(message_2, "reasoning_content"));
          if (J.t((J.has("</think>", answer_5)))) {
            answer_5 = J.call(J.attr(J.item(J.call(J.attr(answer_5, "split"), "</think>"), J.neg(1)), "lstrip"), "\n");
          }
        } else if (J.t((J.has("</think>", content_3)))) {
          reasoning_4 = J.filter("trim", J.call(J.attr(J.item(J.call(J.attr(J.call(J.attr(J.item(J.call(J.attr(content_3, "split"), "</think>"), 0), "rstrip"), "\n"), "split"), "<think>"), J.neg(1)), "lstrip"), "\n"));
          answer_5 = J.call(J.attr(J.item(J.call(J.attr(content_3, "split"), "</think>"), J.neg(1)), "lstrip"), "\n");
        }
        if (J.t(enable_thinking_0)) {
          out.push(J.str("<|im_start|>assistant\n<think>\n"));
          {
            out.push(J.str(J.add(J.add(reasoning_4, "\n</think>\n\n"), answer_5)));
            if (J.t(((v) => J.t(v) ? !J.t(J.test("string", J.attr(message_2, "tool_calls"))) : v)(((v) => J.t(v) ? !J.t(J.test("mapping", J.attr(message_2, "tool_calls"))) : v)(J.test("iterable", J.attr(message_2, "tool_calls")))))) {
              {
                let _items3 = J.iter(J.attr(message_2, "tool_calls"));
                const _loop3 = J.loop(_items3);
                for (let _i3 = 0; _i3 < _items3.length; _i3++) {
                  _loop3.index0 = _i3; const _it3 = _items3[_i3]; let tool_call_6 = _it3;
                  let call_7 = call_0;
                  call_7 = (J.t((J.attr(tool_call_6, "function") !== undefined)) ? J.attr(tool_call_6, "function") : tool_call_6);
                  if (J.t(((v) => J.t(v) ? v : !J.t(J.attr(_loop3, "first")))(((v) => J.t(v) ? answer_5 : v)(J.attr(_loop3, "first"))))) {
                    out.push(J.str("\n"));
                  }
                  out.push(J.str(J.add(J.add("<tool_call>\n{\"name\": \"", J.attr(call_7, "name")), "\", \"arguments\": ")));
                  if (J.t(J.test("string", J.attr(call_7, "arguments")))) {
                    out.push(J.str(J.attr(call_7, "arguments")));
                  } else {
                    out.push(J.str(J.filter("tojson", J.attr(call_7, "arguments"))));
                  }
                  out.push(J.str("}\n</tool_call>"));
                }
              }
            }
            out.push(J.str("<|im_end|>\n"));
          }
        } else {
          out.push(J.str("<|im_start|>assistant\n<think>\n\n</think>\n\n"));
          {
            out.push(J.str(answer_5));
            if (J.t(((v) => J.t(v) ? !J.t(J.test("string", J.attr(message_2, "tool_calls"))) : v)(((v) => J.t(v) ? !J.t(J.test("mapping", J.attr(message_2, "tool_calls"))) : v)(J.test("iterable", J.attr(message_2, "tool_calls")))))) {
              {
                let _items4 = J.iter(J.attr(message_2, "tool_calls"));
                const _loop4 = J.loop(_items4);
                for (let _i4 = 0; _i4 < _items4.length; _i4++) {
                  _loop4.index0 = _i4; const _it4 = _items4[_i4]; let tool_call_8 = _it4;
                  let call_9 = call_0;
                  call_9 = (J.t((J.attr(tool_call_8, "function") !== undefined)) ? J.attr(tool_call_8, "function") : tool_call_8);
                  if (J.t(((v) => J.t(v) ? v : !J.t(J.attr(_loop4, "first")))(((v) => J.t(v) ? answer_5 : v)(J.attr(_loop4, "first"))))) {
                    out.push(J.str("\n"));
                  }
                  out.push(J.str(J.add(J.add("<tool_call>\n{\"name\": \"", J.attr(call_9, "name")), "\", \"arguments\": ")));
                  if (J.t(J.test("string", J.attr(call_9, "arguments")))) {
                    out.push(J.str(J.attr(call_9, "arguments")));
                  } else {
                    out.push(J.str(J.filter("tojson", J.attr(call_9, "arguments"))));
                  }
                  out.push(J.str("}\n</tool_call>"));
                }
              }
            }
            out.push(J.str("<|im_end|>\n"));
          }
        }
      }
    }
  }
  if (J.t(add_generation_prompt_0)) {
    if (J.t(enable_thinking_0)) {
      out.push(J.str("<|im_start|>assistant\n<think>\n"));
    } else {
      out.push(J.str("<|im_start|>assistant\n<think>\n\n</think>\n\n"));
    }
  }
  return out.join("");
}
