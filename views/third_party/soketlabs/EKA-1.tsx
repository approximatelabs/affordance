// Converted from the chat template of soketlabs/EKA-1 by tools/jinja2tsx.py. Regenerate it; do not edit.
import { J } from "../../common/jinja.tsx";

export default function Main(ctx) {
  const out = [];
  let effective_reasoning_effort_0 = ctx["effective_reasoning_effort"];
  let render_extra_keys_0 = ctx["render_extra_keys"];
  let visible_text_0 = ctx["visible_text"];
  let ns_0 = ctx["ns"];
  let bos_token_0 = ctx["bos_token"];
  let reasoning_effort_0 = ctx["reasoning_effort"];
  let enable_thinking_0 = ctx["enable_thinking"];
  let tools_0 = ctx["tools"] ?? null;
  let handled_keys_0 = ctx["handled_keys"];
  let media_type_0 = ctx["media_type"];
  let messages_0 = ctx["messages"];
  let content_0 = ctx["content"];
  let reasoning_content_0 = ctx["reasoning_content"];
  let clear_thinking_0 = ctx["clear_thinking"];
  let _args_0 = ctx["_args"];
  let add_generation_prompt_0 = ctx["add_generation_prompt"];
  out.push(J.str(bos_token_0));
  effective_reasoning_effort_0 = (J.t(((v) => J.t(v) ? (J.has(reasoning_effort_0, ["low", "medium", "high", "max"])) : v)((reasoning_effort_0 !== undefined))) ? reasoning_effort_0 : "max");
  if (J.t(((v) => J.t(v) ? !J.t((effective_reasoning_effort_0 === null)) : v)(((v) => J.t(v) ? v : enable_thinking_0)(!J.t((enable_thinking_0 !== undefined)))))) {
    out.push("<|system|>Reasoning Effort: ", J.str(J.filter("upper", effective_reasoning_effort_0)));
  }
  render_extra_keys_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_3 = k.caller;
    let json_dict_1 = p.length > 0 ? p[0] : "json_dict" in k ? k["json_dict"] : undefined;
    let handled_keys_2 = p.length > 1 ? p[1] : "handled_keys" in k ? k["handled_keys"] : undefined;
    if (J.t(J.test("mapping", json_dict_1))) {
      {
        let _items1 = J.iter(json_dict_1);
        _items1 = _items1.filter(_it1 => { let json_key_4 = _it1; return J.t((!J.has(json_key_4, handled_keys_2))); });
        const _loop1 = J.loop(_items1);
        for (let _i1 = 0; _i1 < _items1.length; _i1++) {
          _loop1.index0 = _i1; const _it1 = _items1[_i1]; let json_key_4 = _it1;
          if (J.t(((v) => J.t(v) ? v : ((v) => J.t(v) ? !J.t(J.test("string", J.item(json_dict_1, json_key_4))) : v)(J.test("sequence", J.item(json_dict_1, json_key_4))))(J.test("mapping", J.item(json_dict_1, json_key_4))))) {
            out.push(J.str(J.concat("\n<", json_key_4, ">", J.filter("safe", J.filter("tojson", J.item(json_dict_1, json_key_4))), "</", json_key_4, ">")));
          } else {
            out.push(J.str(J.concat("\n<", json_key_4, ">", J.filter("string", J.item(json_dict_1, json_key_4)), "</", json_key_4, ">")));
          }
        }
      }
    }
    return out.join("");
  };
  if (J.t(tools_0)) {
    out.push("<|system|>\n# Tools\n\nYou have access to the following functions:\n\n<tools>");
    {
      let _items2 = J.iter(tools_0);
      const _loop2 = J.loop(_items2);
      for (let _i2 = 0; _i2 < _items2.length; _i2++) {
        _loop2.index0 = _i2; const _it2 = _items2[_i2]; let tool_5 = _it2;
        let handled_keys_6 = handled_keys_0;
        if (J.t((J.attr(tool_5, "function") !== undefined))) {
          tool_5 = J.attr(tool_5, "function");
        } else if (J.t((J.has("function", tool_5)))) {
          tool_5 = J.item(tool_5, "function");
        }
        if (J.t(((v) => J.t(v) ? v : !J.t(J.attr(tool_5, "defer_loading")))(!J.t((J.attr(tool_5, "defer_loading") !== undefined))))) {
          out.push(J.str(J.concat("\n<function>\n<name>", J.attr(tool_5, "name"), "</name>")));
          if (J.t((J.attr(tool_5, "description") !== undefined))) {
            out.push(J.str(J.concat("\n<description>", J.filter("trim", J.attr(tool_5, "description")), "</description>")));
          }
          out.push(J.str("\n<parameters>"));
          if (J.t(((v) => J.t(v) ? J.test("mapping", J.attr(J.attr(tool_5, "parameters"), "properties")) : v)(((v) => J.t(v) ? (J.attr(J.attr(tool_5, "parameters"), "properties") !== undefined) : v)(((v) => J.t(v) ? J.test("mapping", J.attr(tool_5, "parameters")) : v)((J.attr(tool_5, "parameters") !== undefined)))))) {
            {
              let _items3 = J.iter(J.filter("items", J.attr(J.attr(tool_5, "parameters"), "properties")));
              const _loop3 = J.loop(_items3);
              for (let _i3 = 0; _i3 < _items3.length; _i3++) {
                _loop3.index0 = _i3; const _it3 = _items3[_i3]; let [param_name_7, param_fields_8] = J.unpack(_it3, 2);
                let handled_keys_9 = handled_keys_6;
                out.push(J.str("\n<parameter>"), J.str(J.concat("\n<name>", param_name_7, "</name>")));
                if (J.t((J.attr(param_fields_8, "type") !== undefined))) {
                  out.push(J.str(J.concat("\n<type>", J.filter("string", J.attr(param_fields_8, "type")), "</type>")));
                }
                if (J.t((J.attr(param_fields_8, "description") !== undefined))) {
                  out.push(J.str(J.concat("\n<description>", J.filter("trim", J.attr(param_fields_8, "description")), "</description>")));
                }
                if (J.t((J.attr(param_fields_8, "enum") !== undefined))) {
                  out.push(J.str(J.concat("\n<enum>", J.filter("safe", J.filter("tojson", J.attr(param_fields_8, "enum"))), "</enum>")));
                }
                handled_keys_9 = ["name", "type", "description", "enum"];
                out.push(J.str(J.call(render_extra_keys_0, param_fields_8, handled_keys_9)), J.str("\n</parameter>"));
              }
            }
          }
          handled_keys_6 = ["type", "properties", "required"];
          out.push(J.str(J.call(render_extra_keys_0, J.attr(tool_5, "parameters"), handled_keys_6)));
          if (J.t(((v) => J.t(v) ? (J.attr(J.attr(tool_5, "parameters"), "required") !== undefined) : v)((J.attr(tool_5, "parameters") !== undefined)))) {
            out.push(J.str(J.concat("\n<required>", J.filter("safe", J.filter("tojson", J.attr(J.attr(tool_5, "parameters"), "required"))), "</required>")));
          }
          out.push(J.str("\n</parameters>"));
          handled_keys_6 = ["type", "name", "description", "parameters", "defer_loading", "strict"];
          out.push(J.str(J.call(render_extra_keys_0, tool_5, handled_keys_6)), J.str("\n</function>"));
        }
      }
    }
    out.push(J.str("\n</tools>"), "\n\nIf you choose to call a function ONLY reply in the following format with NO suffix:\n\n<tool_call>example_function_name\n  <arg_key>example_parameter_1</arg_key>\n  <arg_value>value_1</arg_value>\n  <arg_key>example_parameter_2</arg_key>\n  <arg_value>This is the value for the second parameter\n    that can span\n    multiple lines\n  </arg_value>\n</tool_call>\n\n<IMPORTANT>\nReminder:\n- Function or tool calls MUST follow the specified format: <tool_call>function_name with inner <arg_key></arg_key> and <arg_value></arg_value> blocks, closed by </tool_call>\n- Required parameters MUST be specified\n- You may provide optional reasoning for your function call in natural language BEFORE the function call, but NOT after\n- If there is no function call available, answer the question like normal with your current knowledge and do not tell the user about function calls\n</IMPORTANT>");
  }
  visible_text_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_11 = k.caller;
    let content_10 = p.length > 0 ? p[0] : "content" in k ? k["content"] : undefined;
    if (J.t(J.test("string", content_10))) {
      out.push(J.str(content_10));
    } else if (J.t(((v) => J.t(v) ? !J.t(J.test("mapping", content_10)) : v)(J.test("iterable", content_10)))) {
      {
        let _items4 = J.iter(content_10);
        const _loop4 = J.loop(_items4);
        for (let _i4 = 0; _i4 < _items4.length; _i4++) {
          _loop4.index0 = _i4; const _it4 = _items4[_i4]; let item_12 = _it4;
          let media_type_13 = media_type_0;
          if (J.t(((v) => J.t(v) ? (J.eq(J.attr(item_12, "type"), "text")) : v)(J.test("mapping", item_12)))) {
            out.push(J.str(J.attr(item_12, "text")));
          } else if (J.t(J.test("string", item_12))) {
            out.push(J.str(item_12));
          } else if (J.t(((v) => J.t(v) ? (J.has(J.attr(item_12, "type"), ["image", "image_url", "video", "video_url", "audio", "audio_url", "input_audio"])) : v)(J.test("mapping", item_12)))) {
            media_type_13 = J.filter("replace", J.filter("replace", J.attr(item_12, "type"), "_url", ""), "input_", "");
            out.push(J.str(J.concat("<reminder>You are unable to process this ", media_type_13, " because you don't have multi-modal input ability. Try different methods.</reminder>")));
          }
        }
      }
    } else {
      out.push(J.str(content_10));
    }
    return out.join("");
  };
  ns_0 = J.call(J.namespace, J.kw({"last_user_index": J.neg(1)}));
  {
    let _items5 = J.iter(messages_0);
    const _loop5 = J.loop(_items5);
    for (let _i5 = 0; _i5 < _items5.length; _i5++) {
      _loop5.index0 = _i5; const _it5 = _items5[_i5]; let m_14 = _it5;
      if (J.t((J.eq(J.attr(m_14, "role"), "user")))) {
        J.setattr(ns_0, "last_user_index", J.attr(_loop5, "index0"));
      }
    }
  }
  {
    let _items6 = J.iter(messages_0);
    const _loop6 = J.loop(_items6);
    for (let _i6 = 0; _i6 < _items6.length; _i6++) {
      _loop6.index0 = _i6; const _it6 = _items6[_i6]; let m_15 = _it6;
      let content_16 = content_0;
      let reasoning_content_17 = reasoning_content_0;
      if (J.t((J.eq(J.attr(m_15, "role"), "user")))) {
        out.push("<|user|>", J.str(J.call(visible_text_0, J.attr(m_15, "content"))));
      } else if (J.t((J.eq(J.attr(m_15, "role"), "assistant")))) {
        out.push("<|assistant|>");
        content_16 = J.call(visible_text_0, J.attr(m_15, "content"));
        if (J.t(J.test("string", J.attr(m_15, "reasoning_content")))) {
          reasoning_content_17 = J.attr(m_15, "reasoning_content");
        } else if (J.t((J.has("</think>", content_16)))) {
          reasoning_content_17 = J.item(J.call(J.attr(J.item(J.call(J.attr(content_16, "split"), "</think>"), 0), "split"), "<think>"), J.neg(1));
          content_16 = J.item(J.call(J.attr(content_16, "split"), "</think>"), J.neg(1));
        }
        if (J.t(((v) => J.t(v) ? (reasoning_content_17 !== undefined) : v)(((v) => J.t(v) ? v : (J.gt(J.attr(_loop6, "index0"), J.attr(ns_0, "last_user_index"))))(((v) => J.t(v) ? !J.t(clear_thinking_0) : v)((clear_thinking_0 !== undefined)))))) {
          out.push(J.str(J.add(J.add("<think>", reasoning_content_17), "</think>")));
        } else {
          out.push(J.str("<think></think>"));
        }
        if (J.t(J.call(J.attr(content_16, "strip")))) {
          out.push(J.str(J.call(J.attr(content_16, "strip"))));
        }
        if (J.t(((v) => J.t(v) ? (J.gt(J.filter("length", J.attr(m_15, "tool_calls")), 0)) : v)(((v) => J.t(v) ? J.test("iterable", J.attr(m_15, "tool_calls")) : v)((J.attr(m_15, "tool_calls") !== undefined))))) {
          out.push(J.str("\n"));
          {
            let _items7 = J.iter(J.attr(m_15, "tool_calls"));
            const _loop7 = J.loop(_items7);
            for (let _i7 = 0; _i7 < _items7.length; _i7++) {
              _loop7.index0 = _i7; const _it7 = _items7[_i7]; let tc_18 = _it7;
              let _args_19 = _args_0;
              if (J.t((J.attr(tc_18, "function") !== undefined))) {
                tc_18 = J.attr(tc_18, "function");
              } else if (J.t(J.attr(tc_18, "function"))) {
                tc_18 = J.attr(tc_18, "function");
              }
              out.push(J.str(J.concat("<tool_call>", J.attr(tc_18, "name"), "\n")));
              if (J.t((J.attr(tc_18, "arguments") !== undefined))) {
                _args_19 = J.attr(tc_18, "arguments");
                if (J.t(J.test("string", _args_19))) {
                  _args_19 = J.filter("fromjson", _args_19);
                }
                if (J.t(J.test("mapping", _args_19))) {
                  {
                    let _items8 = J.iter(J.filter("items", _args_19));
                    const _loop8 = J.loop(_items8);
                    for (let _i8 = 0; _i8 < _items8.length; _i8++) {
                      _loop8.index0 = _i8; const _it8 = _items8[_i8]; let [args_name_20, args_value_21] = J.unpack(_it8, 2);
                      out.push(J.str(J.concat("  <arg_key>", args_name_20, "</arg_key>\n")));
                      args_value_21 = (J.t(((v) => J.t(v) ? v : ((v) => J.t(v) ? !J.t(J.test("string", args_value_21)) : v)(J.test("sequence", args_value_21)))(J.test("mapping", args_value_21))) ? J.filter("safe", J.filter("tojson", args_value_21)) : J.filter("string", args_value_21));
                      out.push(J.str(J.concat("  <arg_value>", args_value_21, "</arg_value>\n")));
                    }
                  }
                }
              }
              out.push(J.str("</tool_call>\n"));
            }
          }
        }
      } else if (J.t((J.eq(J.attr(m_15, "role"), "tool")))) {
        if (J.t(((v) => J.t(v) ? v : (!J.eq(J.attr(J.item(messages_0, J.sub(J.attr(_loop6, "index0"), 1)), "role"), "tool")))(J.attr(_loop6, "first")))) {
          out.push(J.str("<|observation|>"));
        }
        if (J.t(J.test("string", J.attr(m_15, "content")))) {
          out.push(J.str(J.add(J.add("<tool_response>\n", J.attr(m_15, "content")), "\n</tool_response>\n")));
        } else if (J.t(((v) => J.t(v) ? (J.eq(J.attr(J.item(J.attr(m_15, "content"), 0), "type"), "tool_reference")) : v)(((v) => J.t(v) ? (J.attr(J.item(J.attr(m_15, "content"), 0), "type") !== undefined) : v)(((v) => J.t(v) ? J.test("mapping", J.item(J.attr(m_15, "content"), 0)) : v)(((v) => J.t(v) ? J.attr(m_15, "content") : v)(((v) => J.t(v) ? !J.t(J.test("mapping", J.attr(m_15, "content"))) : v)(J.test("iterable", J.attr(m_15, "content"))))))))) {
          out.push(J.str("<tool_response>\n<tools>\n"));
          {
            let _items9 = J.iter(J.attr(m_15, "content"));
            const _loop9 = J.loop(_items9);
            for (let _i9 = 0; _i9 < _items9.length; _i9++) {
              _loop9.index0 = _i9; const _it9 = _items9[_i9]; let tr_22 = _it9;
              {
                let _items10 = J.iter(tools_0);
                const _loop10 = J.loop(_items10);
                for (let _i10 = 0; _i10 < _items10.length; _i10++) {
                  _loop10.index0 = _i10; const _it10 = _items10[_i10]; let tool_23 = _it10;
                  if (J.t((J.attr(tool_23, "function") !== undefined))) {
                    tool_23 = J.attr(tool_23, "function");
                  } else if (J.t((J.has("function", tool_23)))) {
                    tool_23 = J.item(tool_23, "function");
                  }
                  if (J.t((J.eq(J.attr(tool_23, "name"), J.attr(tr_22, "name"))))) {
                    out.push(J.str(J.concat("<function>\n<name>", J.attr(tool_23, "name"), "</name>\n</function>\n")));
                  }
                }
              }
            }
          }
          out.push(J.str("</tools>\n</tool_response>\n"));
        } else if (J.t(((v) => J.t(v) ? (J.attr(J.item(J.attr(m_15, "content"), 0), "output") !== undefined) : v)(((v) => J.t(v) ? J.test("mapping", J.item(J.attr(m_15, "content"), 0)) : v)(((v) => J.t(v) ? J.attr(m_15, "content") : v)(((v) => J.t(v) ? !J.t(J.test("mapping", J.attr(m_15, "content"))) : v)(J.test("iterable", J.attr(m_15, "content")))))))) {
          {
            let _items11 = J.iter(J.attr(m_15, "content"));
            const _loop11 = J.loop(_items11);
            for (let _i11 = 0; _i11 < _items11.length; _i11++) {
              _loop11.index0 = _i11; const _it11 = _items11[_i11]; let tr_24 = _it11;
              out.push(J.str(J.add(J.add("<tool_response>\n", J.attr(tr_24, "output")), "\n</tool_response>\n")));
            }
          }
        } else {
          out.push(J.str(J.add(J.add("<tool_response>\n", J.call(visible_text_0, J.attr(m_15, "content"))), "\n</tool_response>\n")));
        }
      } else if (J.t((J.eq(J.attr(m_15, "role"), "system")))) {
        out.push("<|system|>", J.str(J.call(visible_text_0, J.attr(m_15, "content"))));
      }
    }
  }
  if (J.t(add_generation_prompt_0)) {
    out.push("<|assistant|>", J.str((J.t(((v) => J.t(v) ? !J.t(enable_thinking_0) : v)((enable_thinking_0 !== undefined))) ? "<think></think>" : "<think>")));
  }
  return out.join("");
}
