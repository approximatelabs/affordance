// Converted from the chat template of mistralai/Mistral-7B-Instruct-v0.1 by tools/jinja2tsx.py. Regenerate it; do not edit.
import { J } from "../../common/jinja.tsx";

export default function Main(ctx) {
  const out = [];
  let default_system_message_0 = ctx["default_system_message"];
  let ns_sys_0 = ctx["ns_sys"];
  let system_message_0 = ctx["system_message"];
  let loop_messages_0 = ctx["loop_messages"];
  let ns_agg_0 = ctx["ns_agg"];
  let ns_order_0 = ctx["ns_order"];
  let bos_token_0 = ctx["bos_token"];
  let messages_0 = ctx["messages"];
  let ns_c_0 = ctx["ns_c"];
  let merged_content_0 = ctx["merged_content"];
  let current_role_0 = ctx["current_role"];
  let eos_token_0 = ctx["eos_token"];
  default_system_message_0 = "";
  out.push(J.str(bos_token_0));
  if (J.t((J.eq(J.filter("length", messages_0), 0)))) {
    out.push(J.str(J.call(J.raise_exception, "Conversation must have at least one message")));
  }
  if (J.t(((v) => J.t(v) ? (!J.has(J.item(J.item(messages_0, 0), "role"), ["user", "system", "developer"])) : v)((J.eq(J.filter("length", messages_0), 1))))) {
    out.push(J.str(J.call(J.raise_exception, "Conversation must start with a user message or system message")));
  }
  ns_sys_0 = J.call(J.namespace, J.kw({"system_parts": [], "text_parts": [], "previous_role": ""}));
  {
    let _items1 = J.iter(messages_0);
    const _loop1 = J.loop(_items1);
    for (let _i1 = 0; _i1 < _items1.length; _i1++) {
      _loop1.index0 = _i1; const _it1 = _items1[_i1]; let message_1 = _it1;
      if (J.t((J.has(J.item(message_1, "role"), ["system", "developer"])))) {
        if (J.t((J.has(J.attr(ns_sys_0, "previous_role"), ["assistant", "tool"])))) {
          out.push(J.str(J.call(J.raise_exception, J.concat("Unexpected role 'system' after role '", J.attr(ns_sys_0, "previous_role"), "'"))));
        }
        if (J.t(J.test("string", J.item(message_1, "content")))) {
          J.setattr(ns_sys_0, "system_parts", J.add(J.attr(ns_sys_0, "system_parts"), (J.t(J.item(message_1, "content")) ? [J.item(message_1, "content")] : [])));
        } else if (J.t(J.item(message_1, "content"))) {
          J.setattr(ns_sys_0, "text_parts", []);
          {
            let _items2 = J.iter(J.item(message_1, "content"));
            const _loop2 = J.loop(_items2);
            for (let _i2 = 0; _i2 < _items2.length; _i2++) {
              _loop2.index0 = _i2; const _it2 = _items2[_i2]; let block_2 = _it2;
              if (J.t((!J.eq(J.item(block_2, "type"), "text")))) {
                out.push(J.str(J.call(J.raise_exception, "Only text chunks are supported in system message content.")));
              }
              J.setattr(ns_sys_0, "text_parts", J.add(J.attr(ns_sys_0, "text_parts"), (J.t(J.item(block_2, "text")) ? [J.item(block_2, "text")] : [])));
            }
          }
          J.setattr(ns_sys_0, "system_parts", J.add(J.attr(ns_sys_0, "system_parts"), [J.filter("join", J.attr(ns_sys_0, "text_parts"), "\n\n")]));
        }
      }
      J.setattr(ns_sys_0, "previous_role", J.item(message_1, "role"));
    }
  }
  if (J.t((J.gt(J.filter("length", J.attr(ns_sys_0, "system_parts")), 0)))) {
    system_message_0 = J.filter("join", J.attr(ns_sys_0, "system_parts"), "\n\n");
  } else {
    system_message_0 = default_system_message_0;
  }
  loop_messages_0 = messages_0;
  ns_agg_0 = J.call(J.namespace, J.kw({"messages": [], "current_group": [], "current_role": null}));
  {
    let _items3 = J.iter(J.add(loop_messages_0, [({"role": "__sentinel__"})]));
    const _loop3 = J.loop(_items3);
    for (let _i3 = 0; _i3 < _items3.length; _i3++) {
      _loop3.index0 = _i3; const _it3 = _items3[_i3]; let message_3 = _it3;
      let ns_c_4 = ns_c_0;
      let merged_content_5 = merged_content_0;
      message_3 = (J.t((J.eq(J.item(message_3, "role"), "developer"))) ? ({"role": "system", "content": J.item(message_3, "content")}) : message_3);
      if (J.t(((v) => J.t(v) ? v : (J.eq(J.item(message_3, "role"), "tool")))(((v) => J.t(v) ? v : (J.eq(J.item(message_3, "role"), "system")))((!J.eq(J.item(message_3, "role"), J.attr(ns_agg_0, "current_role"))))))) {
        if (J.t((J.eq(J.attr(ns_agg_0, "current_role"), "tool")))) {
          J.setattr(ns_agg_0, "messages", J.add(J.attr(ns_agg_0, "messages"), J.attr(ns_agg_0, "current_group")));
        } else if (J.t(!J.t((J.attr(ns_agg_0, "current_role") === null)))) {
          ns_c_4 = J.call(J.namespace, J.kw({"text_parts": [], "chunks": [], "has_non_text": false, "tool_calls": []}));
          {
            let _items4 = J.iter(J.attr(ns_agg_0, "current_group"));
            const _loop4 = J.loop(_items4);
            for (let _i4 = 0; _i4 < _items4.length; _i4++) {
              _loop4.index0 = _i4; const _it4 = _items4[_i4]; let msg_6 = _it4;
              if (J.t(J.test("string", J.item(msg_6, "content")))) {
                J.setattr(ns_c_4, "text_parts", J.add(J.attr(ns_c_4, "text_parts"), (J.t(J.item(msg_6, "content")) ? [J.item(msg_6, "content")] : [])));
              } else if (J.t(!J.t((J.item(msg_6, "content") === null)))) {
                {
                  let _items5 = J.iter(J.item(msg_6, "content"));
                  const _loop5 = J.loop(_items5);
                  for (let _i5 = 0; _i5 < _items5.length; _i5++) {
                    _loop5.index0 = _i5; const _it5 = _items5[_i5]; let block_7 = _it5;
                    if (J.t((J.eq(J.item(block_7, "type"), "text")))) {
                      J.setattr(ns_c_4, "text_parts", J.add(J.attr(ns_c_4, "text_parts"), (J.t(J.item(block_7, "text")) ? [J.item(block_7, "text")] : [])));
                    } else {
                      if (J.t((J.gt(J.filter("length", J.attr(ns_c_4, "text_parts")), 0)))) {
                        J.setattr(ns_c_4, "chunks", J.add(J.attr(ns_c_4, "chunks"), [({"type": "text", "text": J.filter("join", J.attr(ns_c_4, "text_parts"), "\n\n")})]));
                        J.setattr(ns_c_4, "text_parts", []);
                      }
                      J.setattr(ns_c_4, "chunks", J.add(J.attr(ns_c_4, "chunks"), [block_7]));
                      J.setattr(ns_c_4, "has_non_text", true);
                    }
                  }
                }
              }
              if (J.t(((v) => J.t(v) ? !J.t((J.item(msg_6, "tool_calls") === null)) : v)((J.item(msg_6, "tool_calls") !== undefined)))) {
                J.setattr(ns_c_4, "tool_calls", J.add(J.attr(ns_c_4, "tool_calls"), J.filter("list", J.item(msg_6, "tool_calls"))));
              }
            }
          }
          if (J.t(J.attr(ns_c_4, "has_non_text"))) {
            if (J.t((J.gt(J.filter("length", J.attr(ns_c_4, "text_parts")), 0)))) {
              J.setattr(ns_c_4, "chunks", J.add(J.attr(ns_c_4, "chunks"), [({"type": "text", "text": J.filter("join", J.attr(ns_c_4, "text_parts"), "\n\n")})]));
            }
            merged_content_5 = J.attr(ns_c_4, "chunks");
          } else {
            merged_content_5 = J.filter("join", J.attr(ns_c_4, "text_parts"), "\n\n");
          }
          if (J.t((J.gt(J.filter("length", J.attr(ns_c_4, "tool_calls")), 0)))) {
            J.setattr(ns_agg_0, "messages", J.add(J.attr(ns_agg_0, "messages"), [({"role": J.attr(ns_agg_0, "current_role"), "content": merged_content_5, "tool_calls": J.attr(ns_c_4, "tool_calls")})]));
          } else {
            J.setattr(ns_agg_0, "messages", J.add(J.attr(ns_agg_0, "messages"), [({"role": J.attr(ns_agg_0, "current_role"), "content": merged_content_5})]));
          }
        }
        if (J.t((!J.eq(J.item(message_3, "role"), "__sentinel__")))) {
          J.setattr(ns_agg_0, "current_group", [message_3]);
          J.setattr(ns_agg_0, "current_role", J.item(message_3, "role"));
        }
      } else {
        J.setattr(ns_agg_0, "current_group", J.add(J.attr(ns_agg_0, "current_group"), [message_3]));
      }
    }
  }
  loop_messages_0 = J.attr(ns_agg_0, "messages");
  loop_messages_0 = J.filter("list", J.filter("rejectattr", loop_messages_0, "role", "equalto", "system"));
  if (J.t(((v) => J.t(v) ? v : (J.eq(J.item(J.item(loop_messages_0, 0), "role"), "assistant")))((J.eq(J.filter("length", loop_messages_0), 0))))) {
    loop_messages_0 = J.add([({"role": "user", "content": ""})], loop_messages_0);
  }
  if (J.t(((v) => J.t(v) ? (!J.eq(J.item(J.item(loop_messages_0, 0), "role"), "user")) : v)((J.gt(J.filter("length", loop_messages_0), 0))))) {
    out.push(J.str(J.call(J.raise_exception, J.concat("Conversation must start with a user message, got ", J.item(J.item(loop_messages_0, 0), "role"), "."))));
  }
  ns_order_0 = J.call(J.namespace, J.kw({"previous_role": null}));
  {
    let _items6 = J.iter(loop_messages_0);
    const _loop6 = J.loop(_items6);
    for (let _i6 = 0; _i6 < _items6.length; _i6++) {
      _loop6.index0 = _i6; const _it6 = _items6[_i6]; let message_8 = _it6;
      let current_role_9 = current_role_0;
      current_role_9 = J.item(message_8, "role");
      if (J.t(!J.t((J.attr(ns_order_0, "previous_role") === null)))) {
        if (J.t((J.eq(J.attr(ns_order_0, "previous_role"), "user")))) {
          if (J.t((!J.has(current_role_9, ["assistant", "user"])))) {
            out.push(J.str(J.call(J.raise_exception, J.concat("Unexpected role '", current_role_9, "' after role '", J.attr(ns_order_0, "previous_role"), "'"))));
          }
        } else if (J.t((J.eq(J.attr(ns_order_0, "previous_role"), "assistant")))) {
          if (J.t((!J.has(current_role_9, ["assistant", "user"])))) {
            out.push(J.str(J.call(J.raise_exception, J.concat("Unexpected role '", current_role_9, "' after role '", J.attr(ns_order_0, "previous_role"), "'"))));
          }
        }
      }
      J.setattr(ns_order_0, "previous_role", current_role_9);
    }
  }
  {
    let _items7 = J.iter(loop_messages_0);
    const _loop7 = J.loop(_items7);
    for (let _i7 = 0; _i7 < _items7.length; _i7++) {
      _loop7.index0 = _i7; const _it7 = _items7[_i7]; let message_10 = _it7;
      if (J.t((J.eq(J.item(message_10, "role"), "user")))) {
        out.push(J.str(" [INST] "));
        if (J.t(((v) => J.t(v) ? (!J.eq(system_message_0, "")) : v)((J.eq(J.attr(_loop7, "index0"), 0))))) {
          out.push(J.str(J.concat(system_message_0, "\n\n")));
        }
        if (J.t(J.test("string", J.item(message_10, "content")))) {
          out.push(J.str(J.item(message_10, "content")));
        } else if (J.t((J.gt(J.filter("length", J.item(message_10, "content")), 0)))) {
          {
            let _items8 = J.iter(J.item(message_10, "content"));
            const _loop8 = J.loop(_items8);
            for (let _i8 = 0; _i8 < _items8.length; _i8++) {
              _loop8.index0 = _i8; const _it8 = _items8[_i8]; let block_11 = _it8;
              if (J.t((J.eq(J.item(block_11, "type"), "text")))) {
                out.push(J.str(J.item(block_11, "text")));
              } else {
                out.push(J.str(J.call(J.raise_exception, "Only text chunks are supported in user message content.")));
              }
            }
          }
        } else {
          out.push(J.str(J.call(J.raise_exception, "User message must have a string or a list of chunks in content")));
        }
        out.push(J.str(" [/INST]"));
        if (J.t(((v) => J.t(v) ? (J.eq(J.item(J.item(loop_messages_0, J.attr(_loop7, "index")), "role"), "assistant")) : v)((J.lt(J.attr(_loop7, "index"), J.attr(_loop7, "length")))))) {
          out.push(J.str(" "));
        }
      } else if (J.t((J.eq(J.item(message_10, "role"), "assistant")))) {
        {
          if (J.t(((v) => J.t(v) ? (!J.eq(J.item(message_10, "content"), "")) : v)(J.test("string", J.item(message_10, "content"))))) {
            out.push(J.str(J.item(message_10, "content")));
          } else if (J.t((J.gt(J.filter("length", J.item(message_10, "content")), 0)))) {
            {
              let _items9 = J.iter(J.item(message_10, "content"));
              const _loop9 = J.loop(_items9);
              for (let _i9 = 0; _i9 < _items9.length; _i9++) {
                _loop9.index0 = _i9; const _it9 = _items9[_i9]; let block_12 = _it9;
                if (J.t((J.eq(J.item(block_12, "type"), "text")))) {
                  out.push(J.str(J.item(block_12, "text")));
                } else {
                  out.push(J.str(J.call(J.raise_exception, "Only text chunks are supported in assistant message contents.")));
                }
              }
            }
          } else {
            out.push(J.str(J.call(J.raise_exception, "Assistant message content must be non-empty.")));
          }
          out.push(J.str(eos_token_0));
        }
      } else {
        out.push(J.str(J.call(J.raise_exception, J.concat("Only user and assistant roles are supported, got ", J.item(message_10, "role"), "."))));
      }
    }
  }
  return out.join("");
}
