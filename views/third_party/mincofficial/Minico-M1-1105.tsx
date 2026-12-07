// Converted from the chat template of Mincofficial/Minico-M1-1105 by tools/jinja2tsx.py. Regenerate it; do not edit.
import { J } from "../../common/jinja.tsx";

export default function Main(ctx) {
  const out = [];
  let preserve_thinking_0 = ctx["preserve_thinking"];
  let prefill_think_0 = ctx["prefill_think"];
  let effort_0 = ctx["effort"];
  let effort_aliases_0 = ctx["effort_aliases"];
  let thinking_on_0 = ctx["thinking_on"];
  let format_arg_value_0 = ctx["format_arg_value"];
  let parse_content_0 = ctx["parse_content"];
  let render_tool_calls_0 = ctx["render_tool_calls"];
  let ns_0 = ctx["ns"];
  let messages_0 = ctx["messages"];
  let bos_token_0 = ctx["bos_token"];
  let keep_past_thinking_0 = ctx["keep_past_thinking"];
  let reasoning_effort_0 = ctx["reasoning_effort"];
  let enable_thinking_0 = ctx["enable_thinking"];
  let _ns_0 = ctx["_ns"];
  let tool_calls_ns_0 = ctx["tool_calls_ns"];
  let func_0 = ctx["func"];
  let func_name_0 = ctx["func_name"];
  let func_args_0 = ctx["func_args"];
  let args_ns_0 = ctx["args_ns"];
  let tools_0 = ctx["tools"] ?? null;
  let role_0 = ctx["role"];
  let content_0 = ctx["content"];
  let thinking_0 = ctx["thinking"];
  let keep_thinking_0 = ctx["keep_thinking"];
  let _cfm_tag_0 = ctx["_cfm_tag"];
  let _has_cfm_0 = ctx["_has_cfm"];
  let add_generation_prompt_0 = ctx["add_generation_prompt"];
  out.push(J.str(bos_token_0));
  preserve_thinking_0 = J.filter("default", preserve_thinking_0, J.filter("default", keep_past_thinking_0, false));
  prefill_think_0 = J.filter("default", prefill_think_0, false);
  effort_0 = J.filter("trim", J.filter("lower", J.filter("string", J.filter("default", reasoning_effort_0, "medium", true))));
  effort_aliases_0 = ({"none": "off", "disabled": "off", "false": "off", "no": "off", "minimal": "low", "min": "low", "lite": "low", "med": "medium", "default": "medium", "auto": "medium", "normal": "medium", "xhigh": "max", "extra_high": "max", "very_high": "max", "maximum": "max", "ultra": "max"});
  if (J.t((J.has(effort_0, effort_aliases_0)))) {
    effort_0 = J.item(effort_aliases_0, effort_0);
  }
  if (J.t((!J.has(effort_0, ["off", "low", "medium", "high", "max"])))) {
    effort_0 = "medium";
  }
  if (J.t(((v) => J.t(v) ? !J.t(enable_thinking_0) : v)(((v) => J.t(v) ? !J.t((enable_thinking_0 === null)) : v)((enable_thinking_0 !== undefined))))) {
    effort_0 = "off";
  }
  thinking_on_0 = (!J.eq(effort_0, "off"));
  format_arg_value_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_2 = k.caller;
    let arg_value_1 = p.length > 0 ? p[0] : "arg_value" in k ? k["arg_value"] : undefined;
    if (J.t(J.test("string", arg_value_1))) {
      out.push(J.str(J.add(J.add("'", J.filter("replace", J.filter("replace", J.filter("replace", J.filter("replace", arg_value_1, "\\", "\\\\"), "'", "\\'"), "\n", "\\n"), "\r", "\\r")), "'")));
    } else if (J.t(((v) => J.t(v) ? v : J.test("iterable", arg_value_1))(J.test("mapping", arg_value_1)))) {
      out.push(J.str(J.filter("tojson", arg_value_1)));
    } else {
      out.push(J.str(J.filter("string", arg_value_1)));
    }
    return out.join("");
  };
  parse_content_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_4 = k.caller;
    let content_3 = p.length > 0 ? p[0] : "content" in k ? k["content"] : undefined;
    let _ns_5 = _ns_0;
    if (J.t(J.test("string", content_3))) {
      out.push(J.str(content_3));
    } else if (J.t(J.test("mapping", content_3))) {
      out.push(J.str(J.filter("tojson", content_3)));
    } else if (J.t(J.test("iterable", content_3))) {
      _ns_5 = J.call(J.namespace, J.kw({"result": ""}));
      {
        let _items1 = J.iter(content_3);
        const _loop1 = J.loop(_items1);
        for (let _i1 = 0; _i1 < _items1.length; _i1++) {
          _loop1.index0 = _i1; const _it1 = _items1[_i1]; let item_6 = _it1;
          if (J.t(J.test("string", item_6))) {
            J.setattr(_ns_5, "result", J.add(J.attr(_ns_5, "result"), item_6));
          } else if (J.t(((v) => J.t(v) ? (J.eq(J.call(J.attr(item_6, "get"), "type"), "image")) : v)(J.test("mapping", item_6)))) {
            J.setattr(_ns_5, "result", J.add(J.attr(_ns_5, "result"), "<image>"));
          } else if (J.t(((v) => J.t(v) ? (J.eq(J.call(J.attr(item_6, "get"), "type"), "text")) : v)(J.test("mapping", item_6)))) {
            J.setattr(_ns_5, "result", J.add(J.attr(_ns_5, "result"), J.filter("string", ((v) => J.t(v) ? v : "")(J.call(J.attr(item_6, "get"), "text")))));
          } else {
            J.setattr(_ns_5, "result", J.add(J.attr(_ns_5, "result"), J.filter("tojson", item_6)));
          }
        }
      }
      out.push(J.str(J.attr(_ns_5, "result")));
    }
    return out.join("");
  };
  render_tool_calls_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_8 = k.caller;
    let tool_calls_7 = p.length > 0 ? p[0] : "tool_calls" in k ? k["tool_calls"] : undefined;
    let tool_calls_ns_9 = tool_calls_ns_0;
    tool_calls_ns_9 = J.call(J.namespace, J.kw({"tool_calls": []}));
    {
      let _items2 = J.iter(tool_calls_7);
      const _loop2 = J.loop(_items2);
      for (let _i2 = 0; _i2 < _items2.length; _i2++) {
        _loop2.index0 = _i2; const _it2 = _items2[_i2]; let tool_call_10 = _it2;
        let func_11 = func_0;
        let func_name_12 = func_name_0;
        let func_args_13 = func_args_0;
        let args_ns_14 = args_ns_0;
        func_11 = (J.t((J.has("function", tool_call_10))) ? J.item(tool_call_10, "function") : tool_call_10);
        func_name_12 = J.item(func_11, "name");
        func_args_13 = J.call(J.attr(func_11, "get"), "arguments");
        args_ns_14 = J.call(J.namespace, J.kw({"arg_strings": []}));
        if (J.t(J.test("mapping", func_args_13))) {
          {
            let _items3 = J.iter(J.call(J.attr(func_args_13, "items")));
            const _loop3 = J.loop(_items3);
            for (let _i3 = 0; _i3 < _items3.length; _i3++) {
              _loop3.index0 = _i3; const _it3 = _items3[_i3]; let [arg_name_15, arg_value_16] = J.unpack(_it3, 2);
              J.setattr(args_ns_14, "arg_strings", J.add(J.attr(args_ns_14, "arg_strings"), [J.add(J.add(arg_name_15, "="), J.call(format_arg_value_0, arg_value_16))]));
            }
          }
        } else if (J.t(((v) => J.t(v) ? (!J.has(J.filter("trim", func_args_13), ["", "{}", "null"])) : v)(J.test("string", func_args_13)))) {
          out.push(J.str(J.call(J.raise_exception, "Tool call arguments must be a mapping, got a JSON-encoded string: parse arguments with json.loads() before applying the chat template")));
        }
        J.setattr(tool_calls_ns_9, "tool_calls", J.add(J.attr(tool_calls_ns_9, "tool_calls"), [J.add(J.add(J.add(func_name_12, "("), J.filter("join", J.attr(args_ns_14, "arg_strings"), ", ")), ")")]));
      }
    }
    out.push(J.str(J.add(J.add("<|tool_call_start|>[", J.filter("join", J.attr(tool_calls_ns_9, "tool_calls"), ", ")), "]<|tool_call_end|>")));
    return out.join("");
  };
  ns_0 = J.call(J.namespace, J.kw({"system_prompt": J.add("Reasoning effort: ", effort_0), "last_user_index": J.neg(1)}));
  if (J.t(((v) => J.t(v) ? (J.has(J.item(J.item(messages_0, 0), "role"), ["system", "developer"])) : v)(messages_0))) {
    if (J.t(J.call(J.attr(J.item(messages_0, 0), "get"), "content"))) {
      J.setattr(ns_0, "system_prompt", J.add(J.add(J.attr(ns_0, "system_prompt"), "\n"), J.filter("trim", J.call(parse_content_0, J.item(J.item(messages_0, 0), "content")))));
    }
    messages_0 = J.slice(messages_0, 1, undefined, undefined);
  }
  if (J.t(tools_0)) {
    J.setattr(ns_0, "system_prompt", J.add(J.attr(ns_0, "system_prompt"), "\nList of tools: ["));
    {
      let _items4 = J.iter(tools_0);
      const _loop4 = J.loop(_items4);
      for (let _i4 = 0; _i4 < _items4.length; _i4++) {
        _loop4.index0 = _i4; const _it4 = _items4[_i4]; let tool_17 = _it4;
        if (J.t(!J.t(J.test("string", tool_17)))) {
          tool_17 = J.filter("tojson", tool_17);
        }
        J.setattr(ns_0, "system_prompt", J.add(J.attr(ns_0, "system_prompt"), tool_17));
        if (J.t(!J.t(J.attr(_loop4, "last")))) {
          J.setattr(ns_0, "system_prompt", J.add(J.attr(ns_0, "system_prompt"), ", "));
        }
      }
    }
    J.setattr(ns_0, "system_prompt", J.add(J.attr(ns_0, "system_prompt"), "]"));
  }
  out.push(J.str(J.add(J.add("<|im_start|>system\n", J.attr(ns_0, "system_prompt")), "<|im_end|>\n")));
  {
    let _items5 = J.iter(messages_0);
    const _loop5 = J.loop(_items5);
    for (let _i5 = 0; _i5 < _items5.length; _i5++) {
      _loop5.index0 = _i5; const _it5 = _items5[_i5]; let message_18 = _it5;
      if (J.t((J.eq(J.item(message_18, "role"), "user")))) {
        J.setattr(ns_0, "last_user_index", J.attr(_loop5, "index0"));
      }
    }
  }
  {
    let _items6 = J.iter(messages_0);
    const _loop6 = J.loop(_items6);
    for (let _i6 = 0; _i6 < _items6.length; _i6++) {
      _loop6.index0 = _i6; const _it6 = _items6[_i6]; let message_19 = _it6;
      let role_20 = role_0;
      let content_21 = content_0;
      let thinking_22 = thinking_0;
      let keep_thinking_23 = keep_thinking_0;
      let _cfm_tag_24 = _cfm_tag_0;
      let _has_cfm_25 = _has_cfm_0;
      role_20 = (J.t((J.eq(J.attr(message_19, "role"), "developer"))) ? "system" : J.attr(message_19, "role"));
      out.push(J.str(J.add(J.add("<|im_start|>", role_20), "\n")));
      if (J.t((J.eq(role_20, "assistant")))) {
        content_21 = "";
        if (J.t(J.call(J.attr(message_19, "get"), "content"))) {
          content_21 = J.call(parse_content_0, J.attr(message_19, "content"));
        }
        thinking_22 = ((v) => J.t(v) ? v : J.attr(message_19, "reasoning"))(((v) => J.t(v) ? v : J.attr(message_19, "thinking"))(J.attr(message_19, "reasoning_content")));
        thinking_22 = (J.t(J.test("string", thinking_22)) ? thinking_22 : "");
        if (J.t((J.has("</think>", content_21)))) {
          if (J.t(!J.t(thinking_22))) {
            thinking_22 = J.call(J.attr(J.item(J.call(J.attr(content_21, "split"), "</think>"), 0), "replace"), "<think>", "");
          }
          content_21 = J.item(J.call(J.attr(content_21, "split"), "</think>"), J.neg(1));
        }
        content_21 = J.filter("trim", content_21);
        thinking_22 = J.filter("trim", thinking_22);
        keep_thinking_23 = ((v) => J.t(v) ? v : (J.gt(J.attr(_loop6, "index0"), J.attr(ns_0, "last_user_index"))))(preserve_thinking_0);
        _cfm_tag_24 = "CONTINUE_FINAL_MESSAGE_TAG ";
        _has_cfm_25 = false;
        if (J.t(J.call(J.attr(content_21, "endswith"), J.filter("trim", _cfm_tag_24)))) {
          _has_cfm_25 = true;
          content_21 = J.slice(content_21, undefined, J.sub(J.filter("length", content_21), J.filter("length", J.filter("trim", _cfm_tag_24))), undefined);
        }
        if (J.t(((v) => J.t(v) ? !J.t(_has_cfm_25) : v)(((v) => J.t(v) ? !J.t(thinking_on_0) : v)(J.attr(_loop6, "last"))))) {
          out.push(J.str("<think>\n\n</think>\n\n"));
        }
        {
          if (J.t(((v) => J.t(v) ? ((v) => J.t(v) ? v : ((v) => J.t(v) ? !J.t(_has_cfm_25) : v)(J.attr(_loop6, "last")))(thinking_22) : v)(((v) => J.t(v) ? thinking_on_0 : v)(keep_thinking_23)))) {
            out.push(J.str(J.add(J.add("<think>\n", thinking_22), "\n</think>\n\n")));
          }
          out.push(J.str(content_21));
          if (J.t(J.attr(message_19, "tool_calls"))) {
            out.push(J.str(J.call(render_tool_calls_0, J.attr(message_19, "tool_calls"))));
          }
          if (J.t(_has_cfm_25)) {
            out.push(J.str(_cfm_tag_24));
          } else {
            out.push(J.str("<|im_end|>\n"));
          }
        }
      } else {
        if (J.t(J.call(J.attr(message_19, "get"), "content"))) {
          out.push(J.str(J.call(parse_content_0, J.item(message_19, "content"))));
        }
        out.push(J.str("<|im_end|>\n"));
      }
    }
  }
  if (J.t(add_generation_prompt_0)) {
    out.push(J.str("<|im_start|>assistant\n"));
    if (J.t(!J.t(thinking_on_0))) {
      out.push(J.str("<think>\n\n</think>\n\n"));
    } else if (J.t(prefill_think_0)) {
      out.push(J.str("<think>\n"));
    }
  }
  return out.join("");
}
