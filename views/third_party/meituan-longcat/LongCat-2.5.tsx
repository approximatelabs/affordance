// Converted from the chat template of meituan-longcat/LongCat-2.5 by tools/jinja2tsx.py. Regenerate it; do not edit.
import { J } from "../../common/jinja.tsx";

export default function Main(ctx) {
  const out = [];
  let tool_choice_0 = ctx["tool_choice"];
  let enable_thinking_0 = ctx["enable_thinking"];
  let save_history_reasoning_content_0 = ctx["save_history_reasoning_content"];
  let ns_0 = ctx["ns"];
  let visible_text_0 = ctx["visible_text"];
  let messages_0 = ctx["messages"];
  let thinking_budget_0 = ctx["thinking_budget"];
  let role_0 = ctx["role"];
  let c_0 = ctx["c"];
  let parts_0 = ctx["parts"];
  let msg_0 = ctx["msg"];
  let tools_0 = ctx["tools"] ?? null;
  let reasoning_content_0 = ctx["reasoning_content"];
  let _args_0 = ctx["_args"];
  let add_generation_prompt_0 = ctx["add_generation_prompt"];
  tool_choice_0 = J.filter("default", tool_choice_0, "auto");
  enable_thinking_0 = J.filter("default", enable_thinking_0, false);
  if (J.t(((v) => J.t(v) ? !J.t(J.test("sameas", enable_thinking_0, false)) : v)(!J.t(J.test("sameas", enable_thinking_0, true))))) {
    enable_thinking_0 = false;
  }
  save_history_reasoning_content_0 = J.filter("default", save_history_reasoning_content_0, true);
  ns_0 = J.call(J.namespace, J.kw({"final_messages": [], "tool_types": [], "last_query_index": J.neg(1)}));
  visible_text_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_2 = k.caller;
    let content_1 = p.length > 0 ? p[0] : "content" in k ? k["content"] : undefined;
    if (J.t(J.test("string", content_1))) {
      out.push(J.str(content_1));
    } else if (J.t(((v) => J.t(v) ? !J.t(J.test("mapping", content_1)) : v)(J.test("iterable", content_1)))) {
      {
        let _items1 = J.iter(content_1);
        const _loop1 = J.loop(_items1);
        for (let _i1 = 0; _i1 < _items1.length; _i1++) {
          _loop1.index0 = _i1; const _it1 = _items1[_i1]; let item_3 = _it1;
          if (J.t(((v) => J.t(v) ? (J.eq(J.item(item_3, "type"), "text")) : v)(J.test("mapping", item_3)))) {
            out.push(J.str(J.item(item_3, "text")));
          } else if (J.t(((v) => J.t(v) ? ((v) => J.t(v) ? v : (J.has("image_url", item_3)))((J.eq(J.item(item_3, "type"), "image_url"))) : v)(J.test("mapping", item_3)))) {
            out.push(J.str(J.concat("<longcat_img_start>", J.item(J.item(item_3, "image_url"), "url"), "<longcat_img_end>")));
          } else if (J.t(((v) => J.t(v) ? ((v) => J.t(v) ? v : (J.has("video_url", item_3)))((J.eq(J.item(item_3, "type"), "video_url"))) : v)(J.test("mapping", item_3)))) {
            out.push(J.str(J.concat("<longcat_video_start>", J.item(J.item(item_3, "video_url"), "url"), "<longcat_video_end>")));
          } else if (J.t(J.test("string", item_3))) {
            out.push(J.str(item_3));
          }
        }
      }
    } else {
      out.push(J.str(content_1));
    }
    return out.join("");
  };
  {
    let _items2 = J.iter(messages_0);
    const _loop2 = J.loop(_items2);
    for (let _i2 = 0; _i2 < _items2.length; _i2++) {
      _loop2.index0 = _i2; const _it2 = _items2[_i2]; let message_4 = _it2;
      let role_5 = role_0;
      let c_6 = c_0;
      let parts_7 = parts_0;
      role_5 = J.call(J.attr(message_4, "get"), "role");
      c_6 = J.call(J.attr(message_4, "get"), "content");
      if (J.t(J.test("string", c_6))) {
        J.setattr(ns_0, "final_messages", J.add(J.attr(ns_0, "final_messages"), [message_4]));
      } else if (J.t(((v) => J.t(v) ? !J.t(J.test("mapping", c_6)) : v)(J.test("iterable", c_6)))) {
        parts_7 = J.call(J.namespace, J.kw({"content": [], "thinking": [], "tool_calls": [], "tool_results": []}));
        {
          let _items3 = J.iter(c_6);
          const _loop3 = J.loop(_items3);
          for (let _i3 = 0; _i3 < _items3.length; _i3++) {
            _loop3.index0 = _i3; const _it3 = _items3[_i3]; let item_8 = _it3;
            if (J.t((J.eq(J.item(item_8, "type"), "text")))) {
              J.setattr(parts_7, "content", J.add(J.attr(parts_7, "content"), [J.item(item_8, "text")]));
            } else if (J.t(((v) => J.t(v) ? v : (J.has("image_url", item_8)))((J.eq(J.item(item_8, "type"), "image_url"))))) {
              J.setattr(parts_7, "content", J.add(J.attr(parts_7, "content"), [J.concat("<longcat_img_start>", J.item(J.item(item_8, "image_url"), "url"), "<longcat_img_end>")]));
            } else if (J.t(((v) => J.t(v) ? v : (J.has("video_url", item_8)))((J.eq(J.item(item_8, "type"), "video_url"))))) {
              J.setattr(parts_7, "content", J.add(J.attr(parts_7, "content"), [J.concat("<longcat_video_start>", J.item(J.item(item_8, "video_url"), "url"), "<longcat_video_end>")]));
            } else if (J.t((J.eq(J.item(item_8, "type"), "thinking")))) {
              if (J.t(J.item(item_8, "thinking"))) {
                J.setattr(parts_7, "thinking", J.add(J.attr(parts_7, "thinking"), [J.item(item_8, "thinking")]));
              }
            } else if (J.t((J.eq(J.item(item_8, "type"), "tool_use")))) {
              J.setattr(parts_7, "tool_calls", J.add(J.attr(parts_7, "tool_calls"), [({"id": J.item(item_8, "id"), "type": "function", "function": ({"name": J.item(item_8, "name"), "arguments": J.item(item_8, "input")})})]));
            } else if (J.t((J.eq(J.item(item_8, "type"), "tool_result")))) {
              J.setattr(parts_7, "tool_results", J.add(J.attr(parts_7, "tool_results"), [({"role": "tool", "name": J.call(J.attr(item_8, "get"), "name", ""), "tool_call_id": J.item(item_8, "tool_use_id"), "content": J.call(visible_text_0, J.item(item_8, "content"))})]));
            }
          }
        }
        J.setattr(ns_0, "final_messages", J.add(J.attr(ns_0, "final_messages"), J.attr(parts_7, "tool_results")));
        if (J.t(!J.t(((v) => J.t(v) ? (J.eq(role_5, "user")) : v)(((v) => J.t(v) ? (J.eq(J.filter("length", J.attr(parts_7, "content")), 0)) : v)((J.gt(J.filter("length", J.attr(parts_7, "tool_results")), 0))))))) {
          J.setattr(ns_0, "final_messages", J.add(J.attr(ns_0, "final_messages"), [({"role": role_5, "name": J.call(J.attr(message_4, "get"), "name", ""), "content": J.filter("join", J.attr(parts_7, "content"), ""), "reasoning_content": J.filter("join", J.attr(parts_7, "thinking"), ""), "tool_calls": J.attr(parts_7, "tool_calls")})]));
        }
      } else {
        J.setattr(ns_0, "final_messages", J.add(J.attr(ns_0, "final_messages"), [message_4]));
      }
    }
  }
  messages_0 = J.attr(ns_0, "final_messages");
  {
    let _items4 = J.iter(J.call(J.range, J.filter("length", messages_0)));
    const _loop4 = J.loop(_items4);
    for (let _i4 = 0; _i4 < _items4.length; _i4++) {
      _loop4.index0 = _i4; const _it4 = _items4[_i4]; let idx_9 = _it4;
      let msg_10 = msg_0;
      msg_10 = J.item(messages_0, idx_9);
      if (J.t((J.eq(J.attr(msg_10, "role"), "user")))) {
        J.setattr(ns_0, "last_query_index", idx_9);
      }
    }
  }
  if (J.t(((v) => J.t(v) ? (!J.eq(tool_choice_0, "none")) : v)(tools_0))) {
    out.push(J.str("<longcat_tool_declare>\n"), J.str("# Tools\n"), J.str("You have access to the following tools:\n\n"));
    {
      let _items5 = J.iter(tools_0);
      const _loop5 = J.loop(_items5);
      for (let _i5 = 0; _i5 < _items5.length; _i5++) {
        _loop5.index0 = _i5; const _it5 = _items5[_i5]; let tool_11 = _it5;
        if (J.t((!J.has(J.attr(tool_11, "type"), J.attr(ns_0, "tool_types"))))) {
          J.setattr(ns_0, "tool_types", J.add(J.attr(ns_0, "tool_types"), [J.attr(tool_11, "type")]));
          out.push(J.str(J.concat("## Tool namespace: ", J.attr(tool_11, "type"), "\n\n")));
        }
        if (J.t((J.eq(J.attr(tool_11, "type"), "code_interpreter")))) {
          tool_11 = ({"type": "code_interpreter", "function": ({"name": "code_interpreter_preview", "description": "The code will be executed in a stateful Jupyter notebook sandbox environment, only supports local computation, data processing, and file operations.\nCode sandbox environment (network isolated) Any external network requests or online API calls are prohibited.\nIf online functionality is needed, please use other permitted tools.\nCode will respond with the output of the execution or time out after 60.0 seconds. ", "parameters": ({"type": "object", "properties": ({"language": ({"type": "string", "description": "The programming language of the code to be executed. Available values: python (Default), java, go, js, ts, c, c++."}), "code": ({"type": "string", "description": "Python code to be executed must not include the following:\n- Importing network libraries such as requests, httplib, etc.\n- Any form of HTTP requests.\n- External API calls.\n- Network port operations. Example: ```python\nimport pandas as pd\npd.DataFrame({'A':[1,2]})\n```"}), "timeout": ({"type": "number", "description": "The maximum execution time of the code, in seconds. Default is 60.0."})})}), "required": ["code"]})});
        }
        out.push(J.str(J.add(J.add("### Tool name: ", J.attr(J.attr(tool_11, "function"), "name")), "\n")), J.str(J.add(J.add("Description: ", J.attr(J.attr(tool_11, "function"), "description")), "\n\n")), J.str(J.add(J.add("InputSchema: ", J.filter("tojson", J.attr(J.attr(tool_11, "function"), "parameters"), J.kw({"ensure_ascii": false}))), "\n\n")));
      }
    }
    out.push(J.str("**Note**: For each function call, output the function name and arguments within the following XML format:\n<longcat_tool_call>{function-name}\n<longcat_arg_key>{arg-key-1}</longcat_arg_key>\n<longcat_arg_value>{arg-value-1}</longcat_arg_value>\n<longcat_arg_key>{arg-key-2}</longcat_arg_key>\n<longcat_arg_value>{arg-value-2}</longcat_arg_value>\n...\n</longcat_tool_call>\n"), J.str("</longcat_tool_declare>"));
  }
  {
    let _items6 = J.iter(messages_0);
    const _loop6 = J.loop(_items6);
    for (let _i6 = 0; _i6 < _items6.length; _i6++) {
      _loop6.index0 = _i6; const _it6 = _items6[_i6]; let msg_12 = _it6;
      let thinking_budget_13 = thinking_budget_0;
      let reasoning_content_14 = reasoning_content_0;
      if (J.t(((v) => J.t(v) ? v : (J.eq(J.attr(msg_12, "role"), "system")))((J.eq(J.attr(msg_12, "role"), "user"))))) {
        out.push(J.str((J.t((J.eq(J.attr(msg_12, "role"), "system"))) ? "<longcat_system>" : "<longcat_user>")));
        if (J.t(J.item(msg_12, "files"))) {
          out.push(J.str(J.concat("<longcat_files>\n", J.filter("tojson", J.attr(msg_12, "files"), J.kw({"indent": 2})), "\n</longcat_files>")));
        }
        out.push(J.str(J.attr(msg_12, "content")));
        if (J.t(((v) => J.t(v) ? !J.t((enable_thinking_0 === null)) : v)(save_history_reasoning_content_0))) {
          if (J.t(((v) => J.t(v) ? v : (!J.eq(J.attr(J.item(messages_0, J.add(J.attr(_loop6, "index0"), 1)), "role"), "assistant")))(J.attr(_loop6, "last")))) {
          } else {
            if (J.t((J.eq(enable_thinking_0, true)))) {
              out.push(J.str(" /think_on"));
              if (J.t(thinking_budget_13)) {
                if (J.t((J.lt(thinking_budget_13, 1024)))) {
                  thinking_budget_13 = 1024;
                }
                out.push(J.str(J.concat("\nthinking_budget: < ", thinking_budget_13, ".")));
              }
              out.push(J.str(" "));
            } else if (J.t((J.eq(enable_thinking_0, false)))) {
              out.push(J.str(" /think_off "));
            }
          }
        } else if (J.t(((v) => J.t(v) ? !J.t((enable_thinking_0 === null)) : v)((J.ge(J.attr(_loop6, "index0"), J.attr(ns_0, "last_query_index")))))) {
          if (J.t(((v) => J.t(v) ? v : (!J.eq(J.attr(J.item(messages_0, J.add(J.attr(_loop6, "index0"), 1)), "role"), "assistant")))(J.attr(_loop6, "last")))) {
          } else {
            if (J.t((J.eq(enable_thinking_0, true)))) {
              out.push(J.str(" /think_on"));
              if (J.t(thinking_budget_13)) {
                if (J.t((J.lt(thinking_budget_13, 1024)))) {
                  thinking_budget_13 = 1024;
                }
                out.push(J.str(J.concat("\nthinking_budget: < ", thinking_budget_13, ".")));
              }
              out.push(J.str(" "));
            } else if (J.t((J.eq(enable_thinking_0, false)))) {
              out.push(J.str(" /think_off "));
            }
          }
        }
      } else if (J.t((J.eq(J.attr(msg_12, "role"), "assistant")))) {
        out.push(J.str("<longcat_assistant>"));
        if (J.t(((v) => J.t(v) ? v : (J.gt(J.attr(_loop6, "index0"), J.attr(ns_0, "last_query_index"))))((J.eq(save_history_reasoning_content_0, true))))) {
          if (J.t((J.eq(enable_thinking_0, true)))) {
            if (J.t(J.attr(msg_12, "reasoning_content"))) {
              reasoning_content_14 = J.filter("trim", J.attr(msg_12, "reasoning_content"));
              out.push(J.str(J.concat("<longcat_think>\n", reasoning_content_14, "\n</longcat_think>\n")));
            } else {
              out.push(J.str("<longcat_think>\n\n</longcat_think>\n"));
            }
          } else if (J.t((J.eq(enable_thinking_0, false)))) {
            out.push(J.str("<longcat_think>\n\n</longcat_think>\n"));
          }
        }
        if (J.t(J.attr(msg_12, "content"))) {
          out.push(J.str(J.attr(msg_12, "content")));
        }
        if (J.t(J.attr(msg_12, "tool_calls"))) {
          {
            let _items7 = J.iter(J.attr(msg_12, "tool_calls"));
            const _loop7 = J.loop(_items7);
            for (let _i7 = 0; _i7 < _items7.length; _i7++) {
              _loop7.index0 = _i7; const _it7 = _items7[_i7]; let tool_call_15 = _it7;
              let _args_16 = _args_0;
              out.push(J.str(J.concat("<longcat_tool_call>", J.attr(J.attr(tool_call_15, "function"), "name"), "\n")));
              _args_16 = J.attr(J.attr(tool_call_15, "function"), "arguments");
              {
                let _items8 = J.iter(J.call(J.attr(_args_16, "items")));
                const _loop8 = J.loop(_items8);
                for (let _i8 = 0; _i8 < _items8.length; _i8++) {
                  _loop8.index0 = _i8; const _it8 = _items8[_i8]; let [k_17, v_18] = J.unpack(_it8, 2);
                  out.push(J.str(J.concat("<longcat_arg_key>", k_17, "</longcat_arg_key>\n")), J.str(J.concat("<longcat_arg_value>", (J.t(J.test("string", v_18)) ? v_18 : J.filter("tojson", v_18, J.kw({"ensure_ascii": false}))), "</longcat_arg_value>\n")));
                }
              }
              out.push(J.str("</longcat_tool_call>\n"));
            }
          }
        }
        out.push(J.str("</longcat_s>"));
      } else if (J.t((J.eq(J.attr(msg_12, "role"), "tool")))) {
        if (J.t((!J.eq(J.attr(J.item(messages_0, J.sub(J.attr(_loop6, "index0"), 1)), "role"), "tool")))) {
          out.push(J.str("<longcat_observation>"));
        }
        out.push(J.str(J.concat("<longcat_tool_response>", J.attr(msg_12, "name"), "\n", J.attr(msg_12, "content"), "</longcat_tool_response>")));
        if (J.t((J.eq(J.attr(_loop6, "index0"), J.sub(J.filter("length", messages_0), 1))))) {
        } else if (J.t(((v) => J.t(v) ? (J.eq(J.attr(J.item(messages_0, J.add(J.attr(_loop6, "index0"), 1)), "role"), "assistant")) : v)(((v) => J.t(v) ? v : (J.gt(J.attr(_loop6, "index0"), J.attr(ns_0, "last_query_index"))))(save_history_reasoning_content_0)))) {
          if (J.t((J.eq(enable_thinking_0, true)))) {
            out.push(J.str(" /think_on"));
            if (J.t(thinking_budget_13)) {
              if (J.t((J.lt(thinking_budget_13, 1024)))) {
                thinking_budget_13 = 1024;
              }
              out.push(J.str(J.concat("\nthinking_budget: < ", thinking_budget_13, ".")));
            }
            out.push(J.str(" "));
          } else if (J.t((J.eq(enable_thinking_0, false)))) {
            out.push(J.str(" /think_off "));
          }
        }
      }
    }
  }
  if (J.t(add_generation_prompt_0)) {
    if (J.t(((v) => J.t(v) ? (J.eq(J.attr(J.item(messages_0, J.neg(1)), "role"), "assistant")) : v)(messages_0))) {
      if (J.t((J.eq(enable_thinking_0, true)))) {
        out.push(J.str("<longcat_assistant><longcat_think>"));
      } else {
        out.push(J.str("<longcat_assistant><longcat_think>\n\n</longcat_think>\n"));
      }
    } else if (J.t((J.eq(enable_thinking_0, true)))) {
      out.push(J.str(" /think_on"));
      if (J.t(thinking_budget_0)) {
        if (J.t((J.lt(thinking_budget_0, 1024)))) {
          thinking_budget_0 = 1024;
        }
        out.push(J.str(J.concat("\nthinking_budget: < ", thinking_budget_0, ".")));
      }
      out.push(J.str(" <longcat_assistant><longcat_think>"));
    } else {
      out.push(J.str(" /think_off <longcat_assistant><longcat_think>\n\n</longcat_think>\n"));
    }
  }
  return out.join("");
}
