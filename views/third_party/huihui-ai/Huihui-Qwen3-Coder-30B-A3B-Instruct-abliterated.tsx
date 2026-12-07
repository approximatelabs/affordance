// Converted from the chat template of huihui-ai/Huihui-Qwen3-Coder-30B-A3B-Instruct-abliterated by tools/jinja2tsx.py. Regenerate it; do not edit.
import { J } from "../../common/jinja.tsx";

export default function Main(ctx) {
  const out = [];
  let render_item_list_0 = ctx["render_item_list"];
  let system_message_0 = ctx["system_message"];
  let loop_messages_0 = ctx["loop_messages"];
  let tools_0 = ctx["tools"] ?? null;
  let messages_0 = ctx["messages"];
  let handled_keys_0 = ctx["handled_keys"];
  let normed_json_key_0 = ctx["normed_json_key"];
  let add_generation_prompt_0 = ctx["add_generation_prompt"];
  render_item_list_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_3 = k.caller;
    let item_list_1 = p.length > 0 ? p[0] : "item_list" in k ? k["item_list"] : undefined;
    let tag_name_2 = p.length > 1 ? p[1] : "tag_name" in k ? k["tag_name"] : "required";
    if (J.t(((v) => J.t(v) ? (J.gt(J.filter("length", item_list_1), 0)) : v)(((v) => J.t(v) ? J.test("iterable", item_list_1) : v)((item_list_1 !== undefined))))) {
      if (J.t(tag_name_2)) {
        out.push(J.str(J.concat("\n<", tag_name_2, ">")));
      }
      out.push(J.str("["));
      {
        let _items1 = J.iter(item_list_1);
        const _loop1 = J.loop(_items1);
        for (let _i1 = 0; _i1 < _items1.length; _i1++) {
          _loop1.index0 = _i1; const _it1 = _items1[_i1]; let item_4 = _it1;
          if (J.t((J.gt(J.attr(_loop1, "index"), 1)))) {
            out.push(J.str(", "));
          }
          if (J.t(J.test("string", item_4))) {
            out.push(J.str(J.concat("`", item_4, "`")));
          } else {
            out.push(J.str(item_4));
          }
        }
      }
      out.push(J.str("]"));
      if (J.t(tag_name_2)) {
        out.push(J.str(J.concat("</", tag_name_2, ">")));
      }
    }
    return out.join("");
  };
  if (J.t((J.eq(J.item(J.item(messages_0, 0), "role"), "system")))) {
    system_message_0 = J.item(J.item(messages_0, 0), "content");
    loop_messages_0 = J.slice(messages_0, 1, undefined, undefined);
  } else {
    loop_messages_0 = messages_0;
  }
  if (J.t(!J.t((tools_0 !== undefined)))) {
    tools_0 = [];
  }
  if (J.t((system_message_0 !== undefined))) {
    out.push(J.str(J.add("<|im_start|>system\n", system_message_0)));
  } else {
    if (J.t(((v) => J.t(v) ? (J.gt(J.filter("length", tools_0), 0)) : v)(J.test("iterable", tools_0)))) {
      out.push(J.str("<|im_start|>system\nYou are Qwen, a helpful AI assistant that can interact with a computer to solve tasks."));
    }
  }
  if (J.t(((v) => J.t(v) ? (J.gt(J.filter("length", tools_0), 0)) : v)(J.test("iterable", tools_0)))) {
    out.push(J.str("\n\nYou have access to the following functions:\n\n"), J.str("<tools>"));
    {
      let _items2 = J.iter(tools_0);
      const _loop2 = J.loop(_items2);
      for (let _i2 = 0; _i2 < _items2.length; _i2++) {
        _loop2.index0 = _i2; const _it2 = _items2[_i2]; let tool_5 = _it2;
        if (J.t((J.attr(tool_5, "function") !== undefined))) {
          tool_5 = J.attr(tool_5, "function");
        }
        out.push(J.str(J.concat("\n<function>\n<name>", J.attr(tool_5, "name"), "</name>")), J.str(J.concat("\n<description>", J.filter("trim", J.attr(tool_5, "description")), "</description>")), J.str("\n<parameters>"));
        {
          let _items3 = J.iter(J.filter("items", J.attr(J.attr(tool_5, "parameters"), "properties")));
          const _loop3 = J.loop(_items3);
          for (let _i3 = 0; _i3 < _items3.length; _i3++) {
            _loop3.index0 = _i3; const _it3 = _items3[_i3]; let [param_name_6, param_fields_7] = J.unpack(_it3, 2);
            let handled_keys_8 = handled_keys_0;
            out.push(J.str("\n<parameter>"), J.str(J.concat("\n<name>", param_name_6, "</name>")));
            if (J.t((J.attr(param_fields_7, "type") !== undefined))) {
              out.push(J.str(J.concat("\n<type>", J.filter("string", J.attr(param_fields_7, "type")), "</type>")));
            }
            if (J.t((J.attr(param_fields_7, "description") !== undefined))) {
              out.push(J.str(J.concat("\n<description>", J.filter("trim", J.attr(param_fields_7, "description")), "</description>")));
            }
            out.push(J.str(J.call(render_item_list_0, J.attr(param_fields_7, "enum"), "enum")));
            handled_keys_8 = ["type", "description", "enum", "required"];
            {
              let _items4 = J.iter(J.filter("reject", J.call(J.attr(param_fields_7, "keys")), "in", handled_keys_8));
              const _loop4 = J.loop(_items4);
              for (let _i4 = 0; _i4 < _items4.length; _i4++) {
                _loop4.index0 = _i4; const _it4 = _items4[_i4]; let json_key_9 = _it4;
                let normed_json_key_10 = normed_json_key_0;
                normed_json_key_10 = J.filter("replace", J.filter("replace", J.filter("replace", json_key_9, "-", "_"), " ", "_"), "$", "");
                if (J.t(J.test("mapping", J.item(param_fields_7, json_key_9)))) {
                  out.push(J.str(J.concat("\n<", normed_json_key_10, ">", J.filter("safe", J.filter("tojson", J.item(param_fields_7, json_key_9))), "</", normed_json_key_10, ">")));
                } else {
                  out.push(J.str(J.concat("\n<", normed_json_key_10, ">", J.filter("string", J.item(param_fields_7, json_key_9)), "</", normed_json_key_10, ">")));
                }
              }
            }
            out.push(J.str(J.call(render_item_list_0, J.attr(param_fields_7, "required"), "required")), J.str("\n</parameter>"));
          }
        }
        out.push(J.str(J.call(render_item_list_0, J.attr(J.attr(tool_5, "parameters"), "required"), "required")), J.str("\n</parameters>"));
        if (J.t((J.attr(tool_5, "return") !== undefined))) {
          if (J.t(J.test("mapping", J.attr(tool_5, "return")))) {
            out.push(J.str(J.concat("\n<return>", J.filter("safe", J.filter("tojson", J.attr(tool_5, "return"))), "</return>")));
          } else {
            out.push(J.str(J.concat("\n<return>", J.filter("string", J.attr(tool_5, "return")), "</return>")));
          }
        }
        out.push(J.str("\n</function>"));
      }
    }
    out.push(J.str("\n</tools>"), J.str("\n\nIf you choose to call a function ONLY reply in the following format with NO suffix:\n\n<tool_call>\n<function=example_function_name>\n<parameter=example_parameter_1>\nvalue_1\n</parameter>\n<parameter=example_parameter_2>\nThis is the value for the second parameter\nthat can span\nmultiple lines\n</parameter>\n</function>\n</tool_call>\n\n<IMPORTANT>\nReminder:\n- Function calls MUST follow the specified format: an inner <function=...></function> block must be nested within <tool_call></tool_call> XML tags\n- Required parameters MUST be specified\n- You may provide optional reasoning for your function call in natural language BEFORE the function call, but NOT after\n- If there is no function call available, answer the question like normal with your current knowledge and do not tell the user about function calls\n</IMPORTANT>"));
  }
  if (J.t((system_message_0 !== undefined))) {
    out.push(J.str("<|im_end|>\n"));
  } else {
    if (J.t(((v) => J.t(v) ? (J.gt(J.filter("length", tools_0), 0)) : v)(J.test("iterable", tools_0)))) {
      out.push(J.str("<|im_end|>\n"));
    }
  }
  {
    let _items5 = J.iter(loop_messages_0);
    const _loop5 = J.loop(_items5);
    for (let _i5 = 0; _i5 < _items5.length; _i5++) {
      _loop5.index0 = _i5; const _it5 = _items5[_i5]; let message_11 = _it5;
      if (J.t(((v) => J.t(v) ? (J.gt(J.filter("length", J.attr(message_11, "tool_calls")), 0)) : v)(((v) => J.t(v) ? J.test("iterable", J.attr(message_11, "tool_calls")) : v)(((v) => J.t(v) ? (J.attr(message_11, "tool_calls") !== undefined) : v)((J.eq(J.attr(message_11, "role"), "assistant"))))))) {
        out.push(J.str(J.add("<|im_start|>", J.attr(message_11, "role"))));
        if (J.t(((v) => J.t(v) ? (J.gt(J.filter("length", J.filter("trim", J.attr(message_11, "content"))), 0)) : v)(((v) => J.t(v) ? J.test("string", J.attr(message_11, "content")) : v)((J.attr(message_11, "content") !== undefined))))) {
          out.push(J.str(J.add(J.add("\n", J.filter("trim", J.attr(message_11, "content"))), "\n")));
        }
        {
          let _items6 = J.iter(J.attr(message_11, "tool_calls"));
          const _loop6 = J.loop(_items6);
          for (let _i6 = 0; _i6 < _items6.length; _i6++) {
            _loop6.index0 = _i6; const _it6 = _items6[_i6]; let tool_call_12 = _it6;
            if (J.t((J.attr(tool_call_12, "function") !== undefined))) {
              tool_call_12 = J.attr(tool_call_12, "function");
            }
            out.push(J.str(J.add(J.add("\n<tool_call>\n<function=", J.attr(tool_call_12, "name")), ">\n")));
            if (J.t((J.attr(tool_call_12, "arguments") !== undefined))) {
              {
                let _items7 = J.iter(J.filter("items", J.attr(tool_call_12, "arguments")));
                const _loop7 = J.loop(_items7);
                for (let _i7 = 0; _i7 < _items7.length; _i7++) {
                  _loop7.index0 = _i7; const _it7 = _items7[_i7]; let [args_name_13, args_value_14] = J.unpack(_it7, 2);
                  out.push(J.str(J.add(J.add("<parameter=", args_name_13), ">\n")));
                  args_value_14 = (J.t(J.test("string", args_value_14)) ? args_value_14 : J.filter("string", args_value_14));
                  out.push(J.str(args_value_14), J.str("\n</parameter>\n"));
                }
              }
            }
            out.push(J.str("</function>\n</tool_call>"));
          }
        }
        out.push(J.str("<|im_end|>\n"));
      } else if (J.t(((v) => J.t(v) ? v : (J.eq(J.attr(message_11, "role"), "assistant")))(((v) => J.t(v) ? v : (J.eq(J.attr(message_11, "role"), "system")))((J.eq(J.attr(message_11, "role"), "user")))))) {
        out.push(J.str(J.add(J.add(J.add(J.add(J.add("<|im_start|>", J.attr(message_11, "role")), "\n"), J.attr(message_11, "content")), "<|im_end|>"), "\n")));
      } else if (J.t((J.eq(J.attr(message_11, "role"), "tool")))) {
        if (J.t(((v) => J.t(v) ? (!J.eq(J.attr(J.attr(_loop5, "previtem"), "role"), "tool")) : v)(J.attr(_loop5, "previtem")))) {
          out.push(J.str("<|im_start|>user\n"));
        }
        out.push(J.str("<tool_response>\n"), J.str(J.attr(message_11, "content")), J.str("\n</tool_response>\n"));
        if (J.t(((v) => J.t(v) ? (!J.eq(J.attr(J.attr(_loop5, "nextitem"), "role"), "tool")) : v)(!J.t(J.attr(_loop5, "last"))))) {
          out.push(J.str("<|im_end|>\n"));
        } else if (J.t(J.attr(_loop5, "last"))) {
          out.push(J.str("<|im_end|>\n"));
        }
      } else {
        out.push(J.str(J.add(J.add(J.add(J.add("<|im_start|>", J.attr(message_11, "role")), "\n"), J.attr(message_11, "content")), "<|im_end|>\n")));
      }
    }
  }
  if (J.t(add_generation_prompt_0)) {
    out.push(J.str("<|im_start|>assistant\n"));
  }
  return out.join("");
}
