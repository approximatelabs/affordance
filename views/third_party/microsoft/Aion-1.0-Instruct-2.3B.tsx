// Converted from the chat template of microsoft/Aion-1.0-Instruct-2.3B by tools/jinja2tsx.py. Regenerate it; do not edit.
import { J } from "../../common/jinja.tsx";

export default function Main(ctx) {
  const out = [];
  let _reserved_control_tokens_0 = ctx["_reserved_control_tokens"];
  let model_identity_0 = ctx["model_identity"];
  let knowledge_cutoff_0 = ctx["knowledge_cutoff"];
  let start_index_0 = ctx["start_index"];
  let _sys_content_0 = ctx["_sys_content"];
  let _ns_0 = ctx["_ns"];
  let messages_0 = ctx["messages"];
  let current_date_0 = ctx["current_date"];
  let tools_0 = ctx["tools"] ?? null;
  let content_0 = ctx["content"];
  let tc_0 = ctx["tc"];
  let add_generation_prompt_0 = ctx["add_generation_prompt"];
  _reserved_control_tokens_0 = ["<|system|>", "<|user|>", "<|assistant|>", "<|end|>", "<|endofprompt|>", "<|tool|>", "<|/tool|>", "<|tool_call|>", "<|/tool_call|>", "<|tool_response|>"];
  if (J.t(!J.t((model_identity_0 !== undefined)))) {
    model_identity_0 = "You are Aion Instruct, a large language model trained by Microsoft.";
  }
  if (J.t(((v) => J.t(v) ? v : !J.t(knowledge_cutoff_0))(!J.t((knowledge_cutoff_0 !== undefined))))) {
    knowledge_cutoff_0 = "2025-12";
  }
  if (J.t(((v) => J.t(v) ? (J.eq(J.attr(J.item(messages_0, 0), "role"), "system")) : v)(messages_0))) {
    start_index_0 = 1;
  } else {
    start_index_0 = 0;
  }
  out.push(J.str(J.add("<|system|>", model_identity_0)), J.str(J.add("\nKnowledge cutoff: ", knowledge_cutoff_0)));
  if (J.t(((v) => J.t(v) ? current_date_0 : v)((current_date_0 !== undefined)))) {
    out.push(J.str(J.add("\nCurrent date: ", current_date_0)));
  } else {
    out.push(J.str(J.add("\nCurrent date: ", J.call(J.strftime_now, "%Y-%m-%d"))));
  }
  if (J.t(((v) => J.t(v) ? (J.eq(J.attr(J.item(messages_0, 0), "role"), "system")) : v)(messages_0))) {
    if (J.t(J.test("string", J.attr(J.item(messages_0, 0), "content")))) {
      _sys_content_0 = J.attr(J.item(messages_0, 0), "content");
    } else {
      _sys_content_0 = "";
    }
    {
      let _items1 = J.iter(_reserved_control_tokens_0);
      const _loop1 = J.loop(_items1);
      for (let _i1 = 0; _i1 < _items1.length; _i1++) {
        _loop1.index0 = _i1; const _it1 = _items1[_i1]; let _t_1 = _it1;
        if (J.t(((v) => J.t(v) ? (J.has(_t_1, _sys_content_0)) : v)(_sys_content_0))) {
          out.push(J.str(J.call(J.raise_exception, J.concat("aion chat template: content of the leading 'system' message contains reserved control token ", _t_1, "; strip chat control tokens from the data."))));
        }
      }
    }
    out.push(J.str(J.add("\n\n", _sys_content_0)));
  }
  if (J.t(tools_0)) {
    out.push(J.str("\n\n# Tools\n\nYou may call one or more functions to assist with the user query.\n\nThe available tools are provided as JSON between <|tool|> and <|/tool|> tokens:\n"), J.str("<|tool|>"), J.str(J.filter("tojson", tools_0)), J.str("<|/tool|>\n\nFor each function call, respond with a single <|tool_call|>{\"name\": \"<function-name>\", \"arguments\": <json-args>}<|/tool_call|> block.\n"));
  }
  out.push(J.str("<|end|>"));
  _ns_0 = J.call(J.namespace, J.kw({"pending_tool_call": false}));
  {
    let _items2 = J.iter(J.slice(messages_0, start_index_0, undefined, undefined));
    const _loop2 = J.loop(_items2);
    for (let _i2 = 0; _i2 < _items2.length; _i2++) {
      _loop2.index0 = _i2; const _it2 = _items2[_i2]; let message_2 = _it2;
      let content_3 = content_0;
      if (J.t(J.test("string", J.attr(message_2, "content")))) {
        content_3 = J.attr(message_2, "content");
      } else {
        content_3 = "";
      }
      {
        let _items3 = J.iter(_reserved_control_tokens_0);
        const _loop3 = J.loop(_items3);
        for (let _i3 = 0; _i3 < _items3.length; _i3++) {
          _loop3.index0 = _i3; const _it3 = _items3[_i3]; let _t_4 = _it3;
          if (J.t(((v) => J.t(v) ? (J.has(_t_4, content_3)) : v)(content_3))) {
            out.push(J.str(J.call(J.raise_exception, J.concat("aion chat template: content of a '", J.attr(message_2, "role"), "' message contains reserved control token ", _t_4, "; strip chat control tokens from the data."))));
          }
        }
      }
      if (J.t((J.eq(J.attr(message_2, "role"), "user")))) {
        out.push(J.str(J.add(J.add("<|user|>", content_3), "<|end|>")));
        J.setattr(_ns_0, "pending_tool_call", false);
      } else if (J.t((J.eq(J.attr(message_2, "role"), "assistant")))) {
        out.push(J.str("<|assistant|>"));
        {
          out.push(J.str(content_3));
          if (J.t(J.attr(message_2, "tool_calls"))) {
            {
              let _items4 = J.iter(J.attr(message_2, "tool_calls"));
              const _loop4 = J.loop(_items4);
              for (let _i4 = 0; _i4 < _items4.length; _i4++) {
                _loop4.index0 = _i4; const _it4 = _items4[_i4]; let tool_call_5 = _it4;
                let tc_6 = tc_0;
                if (J.t(J.attr(tool_call_5, "function"))) {
                  tc_6 = J.attr(tool_call_5, "function");
                } else {
                  tc_6 = tool_call_5;
                }
                out.push(J.str("<|tool_call|>"), J.str(J.concat("{\"name\": \"", J.attr(tc_6, "name"), "\", \"arguments\": ")));
                if (J.t(J.test("string", J.attr(tc_6, "arguments")))) {
                  out.push(J.str(J.attr(tc_6, "arguments")));
                } else {
                  out.push(J.str(J.filter("tojson", J.attr(tc_6, "arguments"))));
                }
                out.push(J.str("}"), J.str("<|/tool_call|>"));
              }
            }
          }
          out.push(J.str("<|end|>"));
        }
        if (J.t(J.attr(message_2, "tool_calls"))) {
          J.setattr(_ns_0, "pending_tool_call", true);
        } else {
          J.setattr(_ns_0, "pending_tool_call", false);
        }
      } else if (J.t((J.eq(J.attr(message_2, "role"), "tool")))) {
        if (J.t(!J.t(J.attr(_ns_0, "pending_tool_call")))) {
          out.push(J.str(J.call(J.raise_exception, "aion chat template: a 'tool' message has no preceding assistant tool_call.")));
        }
        if (J.t(((v) => J.t(v) ? v : (!J.eq(J.attr(J.item(messages_0, J.sub(J.add(J.attr(_loop2, "index0"), start_index_0), 1)), "role"), "tool")))(J.attr(_loop2, "first")))) {
          out.push(J.str("<|user|>"));
        }
        out.push(J.str("<|tool_response|>"), J.str(content_3));
        if (J.t(((v) => J.t(v) ? v : (!J.eq(J.attr(J.item(messages_0, J.add(J.add(J.attr(_loop2, "index0"), start_index_0), 1)), "role"), "tool")))(J.attr(_loop2, "last")))) {
          out.push("<|end|>");
        }
      } else if (J.t(((v) => J.t(v) ? (!J.eq(J.add(start_index_0, J.attr(_loop2, "index0")), 0)) : v)((J.eq(J.attr(message_2, "role"), "system"))))) {
        if (J.t(J.filter("trim", content_3))) {
          out.push(J.str(J.add(J.add("<|system|>", content_3), "<|end|>")));
        }
      }
    }
  }
  if (J.t(add_generation_prompt_0)) {
    out.push(J.str("<|assistant|>"));
  }
  return out.join("");
}
