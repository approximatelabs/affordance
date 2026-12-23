// Converted from the chat template of mistralai/Ministral-3-14B-Instruct-2512 by tools/jinja2tsx.py. Regenerate it; do not edit.
import { J } from "../../common/jinja.tsx";

export default function Main(ctx) {
  const out = [];
  let today_0 = ctx["today"];
  let date_parts_0 = ctx["date_parts"];
  let leap_0 = ctx["leap"];
  let yesterday_0 = ctx["yesterday"];
  let default_system_message_0 = ctx["default_system_message"];
  let loop_messages_0 = ctx["loop_messages"];
  let available_tools_0 = ctx["available_tools"];
  let has_tools_0 = ctx["has_tools"];
  let ns_t_0 = ctx["ns_t"];
  let render_content_0 = ctx["render_content"];
  let ns_agg_0 = ctx["ns_agg"];
  let ns_0 = ctx["ns"];
  let ns_order_0 = ctx["ns_order"];
  let bos_token_0 = ctx["bos_token"];
  let messages_0 = ctx["messages"];
  let tools_0 = ctx["tools"] ?? null;
  let tool_function_0 = ctx["tool_function"];
  let description_0 = ctx["description"];
  let parameters_0 = ctx["parameters"];
  let ns_c_0 = ctx["ns_c"];
  let merged_content_0 = ctx["merged_content"];
  let current_role_0 = ctx["current_role"];
  let blocks_0 = ctx["blocks"];
  let user_content_0 = ctx["user_content"];
  let name_0 = ctx["name"];
  let arguments_0 = ctx["arguments"];
  let eos_token_0 = ctx["eos_token"];
  today_0 = J.call(J.strftime_now, "%Y-%m-%d");
  date_parts_0 = J.call(J.namespace, J.kw({"year": J.filter("int", J.slice(today_0, undefined, 4, undefined)), "month": J.filter("int", J.slice(today_0, 5, 7, undefined)), "day": J.filter("int", J.slice(today_0, 8, 10, undefined))}));
  if (J.t((J.gt(J.attr(date_parts_0, "day"), 1)))) {
    J.setattr(date_parts_0, "day", J.sub(J.attr(date_parts_0, "day"), 1));
  } else {
    if (J.t((J.eq(J.attr(date_parts_0, "month"), 1)))) {
      J.setattr(date_parts_0, "month", 12);
      J.setattr(date_parts_0, "year", J.sub(J.attr(date_parts_0, "year"), 1));
    } else {
      J.setattr(date_parts_0, "month", J.sub(J.attr(date_parts_0, "month"), 1));
    }
    if (J.t((J.eq(J.attr(date_parts_0, "month"), 2)))) {
      leap_0 = ((v) => J.t(v) ? ((v) => J.t(v) ? v : (J.eq(J.mod(J.attr(date_parts_0, "year"), 400), 0)))((!J.eq(J.mod(J.attr(date_parts_0, "year"), 100), 0))) : v)((J.eq(J.mod(J.attr(date_parts_0, "year"), 4), 0)));
      J.setattr(date_parts_0, "day", (J.t(leap_0) ? 29 : 28));
    } else {
      J.setattr(date_parts_0, "day", J.item([31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31], J.sub(J.attr(date_parts_0, "month"), 1)));
    }
  }
  yesterday_0 = J.add(J.add(J.add(J.add(J.add(J.add(J.filter("string", J.attr(date_parts_0, "year")), "-"), (J.t((J.lt(J.attr(date_parts_0, "month"), 10))) ? "0" : "")), J.filter("string", J.attr(date_parts_0, "month"))), "-"), (J.t((J.lt(J.attr(date_parts_0, "day"), 10))) ? "0" : "")), J.filter("string", J.attr(date_parts_0, "day")));
  default_system_message_0 = J.concat("You are Ministral-3-14B-Instruct-2512, a Large Language Model (LLM) created by Mistral AI, a French startup headquartered in Paris.\nYou power an AI assistant called Le Chat.\nYour knowledge base was last updated on 2023-10-01.\nThe current date is ", today_0, ".\n\nWhen you're not sure about some information or when the user's request requires up-to-date or specific data, you must use the available tools to fetch the information. Do not hesitate to use tools whenever they can provide a more accurate or complete response. If no relevant tools are available, then clearly state that you don't have the information and avoid making up anything.\nIf the user's question is not clear, ambiguous, or does not provide enough context for you to accurately answer the question, you do not try to answer it right away and you rather ask the user to clarify their request (e.g. \"What are some good restaurants around me?\" => \"Where are you?\" or \"When is the next flight to Tokyo\" => \"Where do you travel from?\").\nYou are always very attentive to dates, in particular you try to resolve dates (e.g. \"yesterday\" is ", yesterday_0, ") and when asked about information at specific dates, you discard information that is at another date.\nYou follow these instructions in all languages, and always respond to the user in the language they use or request.\nNext sections describe the capabilities that you have.\n\n# WEB BROWSING INSTRUCTIONS\n\nYou cannot perform any web search or access internet to open URLs, links etc. If it seems like the user is expecting you to do so, you clarify the situation and ask the user to copy paste the text directly in the chat.\n\n# MULTI-MODAL INSTRUCTIONS\n\nYou have the ability to read images, but you cannot generate images. You also cannot read nor transcribe audio files or videos.\n\n# TOOL CALLING INSTRUCTIONS\n\nYou may have access to tools that you can use to fetch information or perform actions. You must use these tools in the following situations:\n\n1. When the request requires up-to-date information.\n2. When the request requires specific data that you do not have in your knowledge base.\n3. When the request involves actions that you cannot perform without tools.\n\nAlways prioritize using tools to provide the most accurate and helpful response. If tools are not available, inform the user that you cannot perform the requested action at the moment.");
  out.push(J.str(bos_token_0));
  if (J.t((J.eq(J.filter("length", messages_0), 0)))) {
    out.push(J.str(J.call(J.raise_exception, "Conversation must have at least one message")));
  }
  if (J.t(((v) => J.t(v) ? (!J.has(J.item(J.item(messages_0, 0), "role"), ["user", "system", "developer"])) : v)((J.eq(J.filter("length", messages_0), 1))))) {
    out.push(J.str(J.call(J.raise_exception, "Conversation must start with a user message or system message")));
  }
  loop_messages_0 = messages_0;
  if (J.t(((v) => J.t(v) ? (!J.eq(default_system_message_0, "")) : v)((!J.has(J.item(J.item(messages_0, 0), "role"), ["system", "developer"]))))) {
    out.push(J.str(J.concat("[SYSTEM_PROMPT]", default_system_message_0, "[/SYSTEM_PROMPT]")));
  }
  available_tools_0 = "";
  has_tools_0 = false;
  if (J.t(((v) => J.t(v) ? (J.gt(J.filter("length", tools_0), 0)) : v)(((v) => J.t(v) ? !J.t((tools_0 === null)) : v)((tools_0 !== undefined))))) {
    has_tools_0 = true;
    ns_t_0 = J.call(J.namespace, J.kw({"tools": []}));
    {
      let _items1 = J.iter(tools_0);
      const _loop1 = J.loop(_items1);
      for (let _i1 = 0; _i1 < _items1.length; _i1++) {
        _loop1.index0 = _i1; const _it1 = _items1[_i1]; let tool_1 = _it1;
        let tool_function_2 = tool_function_0;
        let description_3 = description_0;
        let parameters_4 = parameters_0;
        tool_function_2 = J.item(tool_1, "function");
        description_3 = (J.t((J.has("description", tool_function_2))) ? J.item(tool_function_2, "description") : null);
        parameters_4 = (J.t((J.has("parameters", tool_function_2))) ? J.item(tool_function_2, "parameters") : null);
        J.setattr(ns_t_0, "tools", J.add(J.attr(ns_t_0, "tools"), [({"type": (J.t((J.has("type", tool_1))) ? J.item(tool_1, "type") : "function"), "function": ({"name": J.item(tool_function_2, "name"), "description": (J.t(!J.t((description_3 === null))) ? description_3 : ""), "parameters": (J.t(!J.t((parameters_4 === null))) ? parameters_4 : ({}))})})]));
      }
    }
    available_tools_0 = J.concat("[AVAILABLE_TOOLS]", J.filter("tojson", J.attr(ns_t_0, "tools")), "[/AVAILABLE_TOOLS]");
  }
  render_content_0 = (...args) => {
    const [p, k] = J.args(args);
    const out = [];
    const caller_9 = k.caller;
    let content_5 = p.length > 0 ? p[0] : "content" in k ? k["content"] : undefined;
    let context_name_6 = p.length > 1 ? p[1] : "context_name" in k ? k["context_name"] : undefined;
    let supported_types_desc_7 = p.length > 2 ? p[2] : "supported_types_desc" in k ? k["supported_types_desc"] : undefined;
    let support_images_8 = p.length > 3 ? p[3] : "support_images" in k ? k["support_images"] : undefined;
    if (J.t(J.test("string", content_5))) {
      out.push(J.str(content_5));
    } else if (J.t(content_5)) {
      {
        let _items2 = J.iter(content_5);
        const _loop2 = J.loop(_items2);
        for (let _i2 = 0; _i2 < _items2.length; _i2++) {
          _loop2.index0 = _i2; const _it2 = _items2[_i2]; let block_10 = _it2;
          if (J.t((J.eq(J.item(block_10, "type"), "text")))) {
            out.push(J.str(J.item(block_10, "text")));
          } else if (J.t(((v) => J.t(v) ? (J.has(J.item(block_10, "type"), ["image", "image_url"])) : v)(support_images_8))) {
            out.push(J.str("[IMG]"));
          } else {
            out.push(J.str(J.call(J.raise_exception, J.concat("Only ", supported_types_desc_7, " chunks are supported in ", context_name_6, "."))));
          }
        }
      }
    } else {
      out.push(J.str(J.call(J.raise_exception, J.concat(context_name_6, " must have non-empty content."))));
    }
    return J.join(out);
  };
  ns_agg_0 = J.call(J.namespace, J.kw({"messages": [], "current_group": [], "current_role": null}));
  {
    let _items3 = J.iter(J.add(loop_messages_0, [({"role": "__sentinel__"})]));
    const _loop3 = J.loop(_items3);
    for (let _i3 = 0; _i3 < _items3.length; _i3++) {
      _loop3.index0 = _i3; const _it3 = _items3[_i3]; let message_11 = _it3;
      let ns_c_12 = ns_c_0;
      let merged_content_13 = merged_content_0;
      message_11 = (J.t((J.eq(J.item(message_11, "role"), "developer"))) ? ({"role": "system", "content": J.item(message_11, "content")}) : message_11);
      if (J.t(((v) => J.t(v) ? v : (J.eq(J.item(message_11, "role"), "tool")))(((v) => J.t(v) ? v : (J.eq(J.item(message_11, "role"), "system")))((!J.eq(J.item(message_11, "role"), J.attr(ns_agg_0, "current_role"))))))) {
        if (J.t((J.eq(J.attr(ns_agg_0, "current_role"), "tool")))) {
          J.setattr(ns_agg_0, "messages", J.add(J.attr(ns_agg_0, "messages"), J.attr(ns_agg_0, "current_group")));
        } else if (J.t(!J.t((J.attr(ns_agg_0, "current_role") === null)))) {
          ns_c_12 = J.call(J.namespace, J.kw({"text_parts": [], "chunks": [], "has_non_text": false, "tool_calls": []}));
          {
            let _items4 = J.iter(J.attr(ns_agg_0, "current_group"));
            const _loop4 = J.loop(_items4);
            for (let _i4 = 0; _i4 < _items4.length; _i4++) {
              _loop4.index0 = _i4; const _it4 = _items4[_i4]; let msg_14 = _it4;
              if (J.t(J.test("string", J.item(msg_14, "content")))) {
                J.setattr(ns_c_12, "text_parts", J.add(J.attr(ns_c_12, "text_parts"), (J.t(J.item(msg_14, "content")) ? [J.item(msg_14, "content")] : [])));
              } else if (J.t(!J.t((J.item(msg_14, "content") === null)))) {
                {
                  let _items5 = J.iter(J.item(msg_14, "content"));
                  const _loop5 = J.loop(_items5);
                  for (let _i5 = 0; _i5 < _items5.length; _i5++) {
                    _loop5.index0 = _i5; const _it5 = _items5[_i5]; let block_15 = _it5;
                    if (J.t((J.eq(J.item(block_15, "type"), "text")))) {
                      J.setattr(ns_c_12, "text_parts", J.add(J.attr(ns_c_12, "text_parts"), (J.t(J.item(block_15, "text")) ? [J.item(block_15, "text")] : [])));
                    } else {
                      if (J.t((J.gt(J.filter("length", J.attr(ns_c_12, "text_parts")), 0)))) {
                        J.setattr(ns_c_12, "chunks", J.add(J.attr(ns_c_12, "chunks"), [({"type": "text", "text": J.filter("join", J.attr(ns_c_12, "text_parts"), "\n\n")})]));
                        J.setattr(ns_c_12, "text_parts", []);
                      }
                      J.setattr(ns_c_12, "chunks", J.add(J.attr(ns_c_12, "chunks"), [block_15]));
                      J.setattr(ns_c_12, "has_non_text", true);
                    }
                  }
                }
              }
              if (J.t(((v) => J.t(v) ? !J.t((J.item(msg_14, "tool_calls") === null)) : v)((J.item(msg_14, "tool_calls") !== undefined)))) {
                J.setattr(ns_c_12, "tool_calls", J.add(J.attr(ns_c_12, "tool_calls"), J.filter("list", J.item(msg_14, "tool_calls"))));
              }
            }
          }
          if (J.t(J.attr(ns_c_12, "has_non_text"))) {
            if (J.t((J.gt(J.filter("length", J.attr(ns_c_12, "text_parts")), 0)))) {
              J.setattr(ns_c_12, "chunks", J.add(J.attr(ns_c_12, "chunks"), [({"type": "text", "text": J.filter("join", J.attr(ns_c_12, "text_parts"), "\n\n")})]));
            }
            merged_content_13 = J.attr(ns_c_12, "chunks");
          } else {
            merged_content_13 = J.filter("join", J.attr(ns_c_12, "text_parts"), "\n\n");
          }
          if (J.t((J.gt(J.filter("length", J.attr(ns_c_12, "tool_calls")), 0)))) {
            J.setattr(ns_agg_0, "messages", J.add(J.attr(ns_agg_0, "messages"), [({"role": J.attr(ns_agg_0, "current_role"), "content": merged_content_13, "tool_calls": J.attr(ns_c_12, "tool_calls")})]));
          } else {
            J.setattr(ns_agg_0, "messages", J.add(J.attr(ns_agg_0, "messages"), [({"role": J.attr(ns_agg_0, "current_role"), "content": merged_content_13})]));
          }
        }
        if (J.t((!J.eq(J.item(message_11, "role"), "__sentinel__")))) {
          J.setattr(ns_agg_0, "current_group", [message_11]);
          J.setattr(ns_agg_0, "current_role", J.item(message_11, "role"));
        }
      } else {
        J.setattr(ns_agg_0, "current_group", J.add(J.attr(ns_agg_0, "current_group"), [message_11]));
      }
    }
  }
  loop_messages_0 = J.attr(ns_agg_0, "messages");
  ns_0 = J.call(J.namespace, J.kw({"available_tools_emitted": false}));
  if (J.t(((v) => J.t(v) ? (!J.has(J.item(J.item(loop_messages_0, 0), "role"), ["user", "system", "assistant"])) : v)((J.gt(J.filter("length", loop_messages_0), 0))))) {
    out.push(J.str(J.call(J.raise_exception, J.concat("Conversation must start with a user, system or assistant message, got ", J.item(J.item(loop_messages_0, 0), "role"), "."))));
  }
  ns_order_0 = J.call(J.namespace, J.kw({"previous_role": null}));
  {
    let _items6 = J.iter(loop_messages_0);
    const _loop6 = J.loop(_items6);
    for (let _i6 = 0; _i6 < _items6.length; _i6++) {
      _loop6.index0 = _i6; const _it6 = _items6[_i6]; let message_16 = _it6;
      let current_role_17 = current_role_0;
      current_role_17 = J.item(message_16, "role");
      if (J.t(!J.t((J.attr(ns_order_0, "previous_role") === null)))) {
        if (J.t((J.eq(J.attr(ns_order_0, "previous_role"), "system")))) {
          if (J.t((!J.has(current_role_17, ["user", "assistant", "system"])))) {
            out.push(J.str(J.call(J.raise_exception, J.concat("Unexpected role '", current_role_17, "' after role '", J.attr(ns_order_0, "previous_role"), "'"))));
          }
        } else if (J.t((J.eq(J.attr(ns_order_0, "previous_role"), "user")))) {
          if (J.t((!J.has(current_role_17, ["assistant", "system", "user"])))) {
            out.push(J.str(J.call(J.raise_exception, J.concat("Unexpected role '", current_role_17, "' after role '", J.attr(ns_order_0, "previous_role"), "'"))));
          }
        } else if (J.t((J.eq(J.attr(ns_order_0, "previous_role"), "assistant")))) {
          if (J.t((!J.has(current_role_17, ["assistant", "user", "tool"])))) {
            out.push(J.str(J.call(J.raise_exception, J.concat("Unexpected role '", current_role_17, "' after role '", J.attr(ns_order_0, "previous_role"), "'"))));
          }
        } else if (J.t((J.eq(J.attr(ns_order_0, "previous_role"), "tool")))) {
          if (J.t((!J.has(current_role_17, ["assistant", "tool", "user"])))) {
            out.push(J.str(J.call(J.raise_exception, J.concat("Unexpected role '", current_role_17, "' after role '", J.attr(ns_order_0, "previous_role"), "'"))));
          }
        }
      }
      J.setattr(ns_order_0, "previous_role", current_role_17);
    }
  }
  {
    let _items7 = J.iter(loop_messages_0);
    const _loop7 = J.loop(_items7);
    for (let _i7 = 0; _i7 < _items7.length; _i7++) {
      _loop7.index0 = _i7; const _it7 = _items7[_i7]; let message_18 = _it7;
      let blocks_19 = blocks_0;
      let user_content_20 = user_content_0;
      if (J.t((J.eq(J.item(message_18, "role"), "user")))) {
        if (J.t(!J.t(J.attr(ns_0, "available_tools_emitted")))) {
          out.push(J.str(available_tools_0));
          J.setattr(ns_0, "available_tools_emitted", true);
        }
        if (J.t(((v) => J.t(v) ? J.item(message_18, "content") : v)(!J.t(J.test("string", J.item(message_18, "content")))))) {
          if (J.t(((v) => J.t(v) ? (J.has(J.item(J.item(J.item(message_18, "content"), 1), "type"), ["image", "image_url"])) : v)(((v) => J.t(v) ? (J.eq(J.item(J.item(J.item(message_18, "content"), 0), "type"), "text")) : v)((J.eq(J.filter("length", J.item(message_18, "content")), 2)))))) {
            blocks_19 = [J.item(J.item(message_18, "content"), 1), J.item(J.item(message_18, "content"), 0)];
          } else {
            blocks_19 = J.item(message_18, "content");
          }
          user_content_20 = blocks_19;
        } else {
          user_content_20 = J.item(message_18, "content");
        }
        out.push(J.str("[INST]"), J.str(J.call(render_content_0, J.kw({"content": user_content_20, "context_name": "user message content", "supported_types_desc": "text, image and image_url", "support_images": true}))), J.str("[/INST]"));
      } else if (J.t((J.eq(J.item(message_18, "role"), "assistant")))) {
        {
          if (J.t(((v) => J.t(v) ? ((v) => J.t(v) ? v : (J.eq(J.filter("length", J.item(message_18, "tool_calls")), 0)))(((v) => J.t(v) ? v : (J.item(message_18, "tool_calls") === null))(!J.t((J.item(message_18, "tool_calls") !== undefined)))) : v)(((v) => J.t(v) ? v : (J.eq(J.filter("length", J.item(message_18, "content")), 0)))(((v) => J.t(v) ? v : (J.eq(J.item(message_18, "content"), "")))((J.item(message_18, "content") === null)))))) {
            out.push(J.str(J.call(J.raise_exception, "Assistant message must have a string or a list of chunks in content or a list of tool calls.")));
          }
          if (J.t(J.item(message_18, "content"))) {
            out.push(J.str(J.call(render_content_0, J.kw({"content": J.item(message_18, "content"), "context_name": "assistant message contents", "supported_types_desc": "text", "support_images": false}))));
          }
          if (J.t(((v) => J.t(v) ? (J.gt(J.filter("length", J.item(message_18, "tool_calls")), 0)) : v)(((v) => J.t(v) ? !J.t((J.item(message_18, "tool_calls") === null)) : v)((J.item(message_18, "tool_calls") !== undefined))))) {
            {
              let _items8 = J.iter(J.item(message_18, "tool_calls"));
              const _loop8 = J.loop(_items8);
              for (let _i8 = 0; _i8 < _items8.length; _i8++) {
                _loop8.index0 = _i8; const _it8 = _items8[_i8]; let tool_21 = _it8;
                let name_22 = name_0;
                let arguments_23 = arguments_0;
                out.push(J.str("[TOOL_CALLS]"));
                name_22 = J.item(J.item(tool_21, "function"), "name");
                arguments_23 = J.item(J.item(tool_21, "function"), "arguments");
                if (J.t(!J.t(J.test("string", arguments_23)))) {
                  arguments_23 = J.filter("safe", J.filter("tojson", arguments_23));
                } else if (J.t((J.eq(arguments_23, "")))) {
                  arguments_23 = "{}";
                }
                out.push(J.str(J.concat(name_22, "[ARGS]", arguments_23)));
              }
            }
          }
          out.push(J.str(eos_token_0));
        }
      } else if (J.t((J.eq(J.item(message_18, "role"), "tool")))) {
        out.push(J.str(J.concat("[TOOL_RESULTS]", J.filter("string", J.item(message_18, "content")), "[/TOOL_RESULTS]")));
      } else if (J.t((J.eq(J.item(message_18, "role"), "system")))) {
        out.push(J.str("[SYSTEM_PROMPT]"), J.str(J.call(render_content_0, J.kw({"content": J.item(message_18, "content"), "context_name": "system message contents", "supported_types_desc": "text", "support_images": false}))), J.str("[/SYSTEM_PROMPT]"));
      } else {
        out.push(J.str(J.call(J.raise_exception, J.concat("Only user, assistant, system and tool roles are supported, got ", J.item(message_18, "role"), "."))));
      }
    }
  }
  return J.join(out);
}
