// Converted from the chat template of ibm-granite/granite-switch-4.1-30b by tools/jinja2tsx.py. Regenerate it; do not edit.
import { J } from "../../common/jinja.tsx";

export default function Main(ctx) {
  const out = [];
  let adapter_map_0 = ctx["adapter_map"];
  let head_names_0 = ctx["head_names"];
  let adapter_token_0 = ctx["adapter_token"];
  let adapter_type_0 = ctx["adapter_type"];
  let adapter_invocation_text_0 = ctx["adapter_invocation_text"];
  let adapter_invocation_drop_chars_0 = ctx["adapter_invocation_drop_chars"];
  let adapter_invocation_site_0 = ctx["adapter_invocation_site"];
  let head_mode_0 = ctx["head_mode"];
  let add_generation_prompt_0 = ctx["add_generation_prompt"];
  let tools_system_message_prefix_0 = ctx["tools_system_message_prefix"];
  let tools_system_message_suffix_0 = ctx["tools_system_message_suffix"];
  let documents_system_message_prefix_0 = ctx["documents_system_message_prefix"];
  let documents_system_message_suffix_0 = ctx["documents_system_message_suffix"];
  let tools_0 = ctx["tools"] ?? null;
  let ns_0 = ctx["ns"];
  let _gs_role_body_0 = ctx["_gs_role_body"];
  let _gs_role_parts_0 = ctx["_gs_role_parts"];
  let adapter_name_0 = ctx["adapter_name"];
  let available_tools_0 = ctx["available_tools"];
  let documents_0 = ctx["documents"] ?? null;
  let messages_0 = ctx["messages"];
  let _msg_idx_0 = ctx["_msg_idx"];
  let content_0 = ctx["content"];
  let _parts_0 = ctx["_parts"];
  adapter_map_0 = ({"guardian-core": ({"token": "<|guardian-core|>", "type": "alora", "invocation_text": "<guardian>", "invocation_drop_chars": 1}), "answerability": ({"token": "<|answerability|>", "type": "alora", "invocation_text": "<|start_of_role|>assistant<|end_of_role|>", "invocation_drop_chars": 17}), "citations": ({"token": "<|citations|>", "type": "lora"}), "hallucination_detection": ({"token": "<|hallucination_detection|>", "type": "lora"}), "query_clarification": ({"token": "<|query_clarification|>", "type": "alora", "invocation_text": "<|start_of_role|>assistant<|end_of_role|>", "invocation_drop_chars": 17}), "query_rewrite": ({"token": "<|query_rewrite|>", "type": "alora", "invocation_text": "<|start_of_role|>assistant<|end_of_role|>", "invocation_drop_chars": 17}), "decision": ({"token": "<|decision|>", "type": "alora", "invocation_text": "<|start_of_role|>user<|end_of_role|>", "invocation_drop_chars": 17, "invocation_site": "role_header"})});
  head_names_0 = [];
  adapter_token_0 = "";
  adapter_type_0 = "";
  adapter_invocation_text_0 = "";
  adapter_invocation_drop_chars_0 = 1;
  adapter_invocation_site_0 = "";
  if (J.t(((v) => J.t(v) ? (J.has(adapter_name_0, adapter_map_0)) : v)((adapter_name_0 !== undefined)))) {
    adapter_token_0 = J.item(J.item(adapter_map_0, adapter_name_0), "token");
    adapter_type_0 = J.item(J.item(adapter_map_0, adapter_name_0), "type");
    if (J.t((J.eq(J.item(J.item(adapter_map_0, adapter_name_0), "type"), "alora")))) {
      adapter_invocation_text_0 = J.item(J.item(adapter_map_0, adapter_name_0), "invocation_text");
      adapter_invocation_drop_chars_0 = J.item(J.item(adapter_map_0, adapter_name_0), "invocation_drop_chars");
      if (J.t((J.has("invocation_site", J.item(adapter_map_0, adapter_name_0))))) {
        adapter_invocation_site_0 = J.item(J.item(adapter_map_0, adapter_name_0), "invocation_site");
      }
    }
  }
  head_mode_0 = ((v) => J.t(v) ? (J.has(adapter_name_0, head_names_0)) : v)((adapter_name_0 !== undefined));
  if (J.t(head_mode_0)) {
    add_generation_prompt_0 = false;
  }
  tools_system_message_prefix_0 = "You are a helpful assistant with access to the following tools. You may call one or more tools to assist with the user query.\n\nYou are provided with function signatures within <tools></tools> XML tags:\n<tools>";
  tools_system_message_suffix_0 = "\n</tools>\n\nFor each tool call, return a json object with function name and arguments within <tool_call></tool_call> XML tags:\n<tool_call>\n{\"name\": <function-name>, \"arguments\": <args-json-object>}\n</tool_call>. If a tool does not exist in the provided list of tools, notify the user that you do not have the ability to fulfill the request.";
  documents_system_message_prefix_0 = "You are a helpful assistant with access to the following documents. You may use one or more documents to assist with the user query.\n\nYou are given a list of documents within <documents></documents> XML tags:\n<documents>";
  documents_system_message_suffix_0 = "\n</documents>\n\nWrite the response to the user's input by strictly aligning with the facts in the provided documents. If the information needed to answer the question is not available in the documents, inform the user that the question cannot be answered based on the available data.";
  if (J.t(((v) => J.t(v) ? available_tools_0 : v)((available_tools_0 !== undefined)))) {
    tools_0 = available_tools_0;
  }
  ns_0 = J.call(J.namespace, J.kw({"tools_system_message": tools_system_message_prefix_0, "documents_system_message": documents_system_message_prefix_0, "system_message": "", "adapter_token": adapter_token_0, "adapter_type": adapter_type_0, "adapter_invocation_text": adapter_invocation_text_0, "adapter_invocation_drop_chars": adapter_invocation_drop_chars_0, "adapter_invocation_site": adapter_invocation_site_0, "alora_target_idx": J.neg(1), "skip_next_role_marker": false}));
  if (J.t(tools_0)) {
    {
      let _items1 = J.iter(tools_0);
      const _loop1 = J.loop(_items1);
      for (let _i1 = 0; _i1 < _items1.length; _i1++) {
        _loop1.index0 = _i1; const _it1 = _items1[_i1]; let tool_1 = _it1;
        J.setattr(ns_0, "tools_system_message", J.add(J.add(J.attr(ns_0, "tools_system_message"), "\n"), J.filter("tojson", tool_1)));
      }
    }
    J.setattr(ns_0, "tools_system_message", J.add(J.attr(ns_0, "tools_system_message"), tools_system_message_suffix_0));
  } else {
    J.setattr(ns_0, "tools_system_message", "");
  }
  if (J.t(documents_0)) {
    {
      let _items2 = J.iter(documents_0);
      const _loop2 = J.loop(_items2);
      for (let _i2 = 0; _i2 < _items2.length; _i2++) {
        _loop2.index0 = _i2; const _it2 = _items2[_i2]; let document_2 = _it2;
        J.setattr(ns_0, "documents_system_message", J.add(J.add(J.attr(ns_0, "documents_system_message"), "\n"), J.filter("tojson", document_2)));
      }
    }
    J.setattr(ns_0, "documents_system_message", J.add(J.attr(ns_0, "documents_system_message"), documents_system_message_suffix_0));
  } else {
    J.setattr(ns_0, "documents_system_message", "");
  }
  if (J.t(((v) => J.t(v) ? (J.eq(J.attr(ns_0, "adapter_type"), "lora")) : v)(J.attr(ns_0, "adapter_token")))) {
    out.push(J.str(J.attr(ns_0, "adapter_token")));
    J.setattr(ns_0, "skip_next_role_marker", true);
  }
  if (J.t((J.eq(J.attr(J.item(messages_0, 0), "role"), "system")))) {
    if (J.t(J.test("string", J.attr(J.item(messages_0, 0), "content")))) {
      J.setattr(ns_0, "system_message", J.attr(J.item(messages_0, 0), "content"));
    } else if (J.t(J.test("iterable", J.attr(J.item(messages_0, 0), "content")))) {
      {
        let _items3 = J.iter(J.attr(J.item(messages_0, 0), "content"));
        const _loop3 = J.loop(_items3);
        for (let _i3 = 0; _i3 < _items3.length; _i3++) {
          _loop3.index0 = _i3; const _it3 = _items3[_i3]; let entry_3 = _it3;
          if (J.t((J.eq(J.attr(entry_3, "type"), "text")))) {
            if (J.t((!J.eq(J.attr(ns_0, "system_message"), "")))) {
              J.setattr(ns_0, "system_message", J.add(J.attr(ns_0, "system_message"), "\n"));
            }
            J.setattr(ns_0, "system_message", J.add(J.attr(ns_0, "system_message"), J.attr(entry_3, "text")));
          }
        }
      }
    }
    if (J.t(((v) => J.t(v) ? documents_0 : v)(tools_0))) {
      J.setattr(ns_0, "system_message", J.add(J.add(J.add(J.add(J.attr(ns_0, "system_message"), "\n\n"), J.attr(ns_0, "tools_system_message")), "\n\n"), J.attr(ns_0, "documents_system_message")));
    } else if (J.t(tools_0)) {
      J.setattr(ns_0, "system_message", J.add(J.add(J.attr(ns_0, "system_message"), "\n\n"), J.attr(ns_0, "tools_system_message")));
    } else if (J.t(documents_0)) {
      J.setattr(ns_0, "system_message", J.add(J.add(J.attr(ns_0, "system_message"), "\n\n"), J.attr(ns_0, "documents_system_message")));
    }
  } else {
    if (J.t(((v) => J.t(v) ? documents_0 : v)(tools_0))) {
      J.setattr(ns_0, "system_message", J.add(J.add(J.attr(ns_0, "tools_system_message"), "\n\n"), J.attr(ns_0, "documents_system_message")));
    } else if (J.t(tools_0)) {
      J.setattr(ns_0, "system_message", J.attr(ns_0, "tools_system_message"));
    } else if (J.t(documents_0)) {
      J.setattr(ns_0, "system_message", J.attr(ns_0, "documents_system_message"));
    }
  }
  if (J.t(J.attr(ns_0, "system_message"))) {
    if (J.t(J.attr(ns_0, "skip_next_role_marker"))) {
      J.setattr(ns_0, "skip_next_role_marker", false);
    } else {
      out.push(J.str("<|start_of_role|>"));
    }
    out.push(J.str(J.add(J.add("system<|end_of_role|>", J.attr(ns_0, "system_message")), "<|end_of_text|>\n")));
  }
  if (J.t(((v) => J.t(v) ? (!J.eq(J.attr(ns_0, "adapter_invocation_site"), "role_header")) : v)(((v) => J.t(v) ? J.attr(ns_0, "adapter_invocation_text") : v)((J.eq(J.attr(ns_0, "adapter_type"), "alora")))))) {
    {
      let _items4 = J.iter(messages_0);
      const _loop4 = J.loop(_items4);
      for (let _i4 = 0; _i4 < _items4.length; _i4++) {
        _loop4.index0 = _i4; const _it4 = _items4[_i4]; let _msg_4 = _it4;
        let _msg_idx_5 = _msg_idx_0;
        if (J.t((J.eq(J.attr(_msg_4, "role"), "user")))) {
          if (J.t(((v) => J.t(v) ? (J.has(J.attr(ns_0, "adapter_invocation_text"), J.attr(_msg_4, "content"))) : v)(J.test("string", J.attr(_msg_4, "content"))))) {
            J.setattr(ns_0, "alora_target_idx", J.attr(_loop4, "index0"));
          } else if (J.t(((v) => J.t(v) ? J.test("iterable", J.attr(_msg_4, "content")) : v)(!J.t(J.test("string", J.attr(_msg_4, "content")))))) {
            _msg_idx_5 = J.attr(_loop4, "index0");
            {
              let _items5 = J.iter(J.attr(_msg_4, "content"));
              const _loop5 = J.loop(_items5);
              for (let _i5 = 0; _i5 < _items5.length; _i5++) {
                _loop5.index0 = _i5; const _it5 = _items5[_i5]; let _entry_6 = _it5;
                if (J.t(((v) => J.t(v) ? (J.has(J.attr(ns_0, "adapter_invocation_text"), J.attr(_entry_6, "text"))) : v)((J.eq(J.attr(_entry_6, "type"), "text"))))) {
                  J.setattr(ns_0, "alora_target_idx", _msg_idx_5);
                }
              }
            }
          }
        }
      }
    }
  }
  {
    const captured = (() => {
    const out = [];
    {
      let _items6 = J.iter(messages_0);
      const _loop6 = J.loop(_items6);
      for (let _i6 = 0; _i6 < _items6.length; _i6++) {
        _loop6.index0 = _i6; const _it6 = _items6[_i6]; let message_7 = _it6;
        let content_8 = content_0;
        let _parts_9 = _parts_0;
        content_8 = J.call(J.namespace, J.kw({"val": ""}));
        if (J.t(J.test("string", J.attr(message_7, "content")))) {
          J.setattr(content_8, "val", J.attr(message_7, "content"));
        } else {
          if (J.t(J.test("iterable", J.attr(message_7, "content")))) {
            {
              let _items7 = J.iter(J.attr(message_7, "content"));
              const _loop7 = J.loop(_items7);
              for (let _i7 = 0; _i7 < _items7.length; _i7++) {
                _loop7.index0 = _i7; const _it7 = _items7[_i7]; let entry_10 = _it7;
                if (J.t((J.eq(J.attr(entry_10, "type"), "text")))) {
                  if (J.t((!J.eq(J.attr(content_8, "val"), "")))) {
                    J.setattr(content_8, "val", J.add(J.attr(content_8, "val"), "\n"));
                  }
                  J.setattr(content_8, "val", J.add(J.attr(content_8, "val"), J.attr(entry_10, "text")));
                } else if (J.t((J.has("audio", J.attr(entry_10, "type"))))) {
                  J.setattr(content_8, "val", J.add(J.attr(content_8, "val"), "<|audio|>"));
                }
              }
            }
          }
        }
        if (J.t((J.eq(J.attr(_loop6, "index0"), J.attr(ns_0, "alora_target_idx"))))) {
          _parts_9 = J.call(J.attr(J.attr(content_8, "val"), "rsplit"), J.attr(ns_0, "adapter_invocation_text"), 1);
          if (J.t((J.gt(J.filter("length", _parts_9), 1)))) {
            J.setattr(content_8, "val", J.add(J.add(J.add(J.item(_parts_9, 0), J.attr(ns_0, "adapter_token")), J.slice(J.attr(ns_0, "adapter_invocation_text"), J.attr(ns_0, "adapter_invocation_drop_chars"), undefined, undefined)), J.item(_parts_9, 1)));
          }
        }
        if (J.t(((v) => J.t(v) ? v : ((v) => J.t(v) ? !J.t(J.attr(_loop6, "first")) : v)((J.eq(J.attr(message_7, "role"), "system"))))((J.eq(J.attr(message_7, "role"), "user"))))) {
          if (J.t(J.attr(ns_0, "skip_next_role_marker"))) {
            J.setattr(ns_0, "skip_next_role_marker", false);
          } else {
            if (J.t(J.attr(ns_0, "skip_next_role_marker"))) {
              J.setattr(ns_0, "skip_next_role_marker", false);
            } else {
              out.push(J.str("<|start_of_role|>"));
            }
            out.push(J.str(""));
          }
          out.push(J.str(J.add(J.add(J.add(J.attr(message_7, "role"), "<|end_of_role|>"), J.attr(content_8, "val")), "<|end_of_text|>\n")));
        } else if (J.t((J.eq(J.attr(message_7, "role"), "assistant")))) {
          if (J.t(J.attr(ns_0, "skip_next_role_marker"))) {
            J.setattr(ns_0, "skip_next_role_marker", false);
          } else {
            if (J.t(J.attr(ns_0, "skip_next_role_marker"))) {
              J.setattr(ns_0, "skip_next_role_marker", false);
            } else {
              out.push(J.str("<|start_of_role|>"));
            }
            out.push(J.str(""));
          }
          out.push(J.str(J.add(J.add(J.attr(message_7, "role"), "<|end_of_role|>"), J.attr(content_8, "val"))));
          if (J.t(J.attr(message_7, "tool_calls"))) {
            {
              let _items8 = J.iter(J.attr(message_7, "tool_calls"));
              const _loop8 = J.loop(_items8);
              for (let _i8 = 0; _i8 < _items8.length; _i8++) {
                _loop8.index0 = _i8; const _it8 = _items8[_i8]; let tool_call_11 = _it8;
                if (J.t(((v) => J.t(v) ? v : !J.t(J.attr(_loop8, "first")))(((v) => J.t(v) ? J.attr(content_8, "val") : v)(J.attr(_loop8, "first"))))) {
                  out.push(J.str("\n"));
                }
                if (J.t(J.attr(tool_call_11, "function"))) {
                  tool_call_11 = J.attr(tool_call_11, "function");
                }
                out.push(J.str("<tool_call>\n{\"name\": \""), J.str(J.attr(tool_call_11, "name")), J.str("\", \"arguments\": "));
                if (J.t(J.test("string", J.attr(tool_call_11, "arguments")))) {
                  out.push(J.str(J.attr(tool_call_11, "arguments")));
                } else {
                  out.push(J.str(J.filter("tojson", J.attr(tool_call_11, "arguments"))));
                }
                out.push(J.str("}\n</tool_call>"));
              }
            }
          }
          out.push(J.str("<|end_of_text|>\n"));
        } else if (J.t((J.eq(J.attr(message_7, "role"), "tool")))) {
          if (J.t(((v) => J.t(v) ? v : (!J.eq(J.attr(J.item(messages_0, J.sub(J.attr(_loop6, "index0"), 1)), "role"), "tool")))(J.attr(_loop6, "first")))) {
            if (J.t(J.attr(ns_0, "skip_next_role_marker"))) {
              J.setattr(ns_0, "skip_next_role_marker", false);
            } else {
              out.push(J.str("<|start_of_role|>"));
            }
            out.push(J.str("user<|end_of_role|>"));
          }
          out.push(J.str("\n<tool_response>\n"), J.str(J.attr(content_8, "val")), J.str("\n</tool_response>"));
          if (J.t(((v) => J.t(v) ? v : (!J.eq(J.attr(J.item(messages_0, J.add(J.attr(_loop6, "index0"), 1)), "role"), "tool")))(J.attr(_loop6, "last")))) {
            out.push(J.str("<|end_of_text|>\n"));
          }
        }
      }
    }
    return J.join(out);
    })();
    _gs_role_body_0 = captured;
  }
  if (J.t(((v) => J.t(v) ? (J.eq(J.attr(ns_0, "adapter_invocation_site"), "role_header")) : v)(((v) => J.t(v) ? (J.eq(J.attr(ns_0, "adapter_type"), "alora")) : v)(J.attr(ns_0, "adapter_token"))))) {
    _gs_role_parts_0 = J.call(J.attr(_gs_role_body_0, "rsplit"), J.attr(ns_0, "adapter_invocation_text"), 1);
    if (J.t((J.gt(J.filter("length", _gs_role_parts_0), 1)))) {
      out.push(J.str(J.add(J.add(J.add(J.item(_gs_role_parts_0, 0), J.attr(ns_0, "adapter_token")), J.slice(J.attr(ns_0, "adapter_invocation_text"), J.attr(ns_0, "adapter_invocation_drop_chars"), undefined, undefined)), J.item(_gs_role_parts_0, 1))));
    } else {
      out.push(J.str(_gs_role_body_0));
    }
  } else {
    out.push(J.str(_gs_role_body_0));
  }
  if (J.t(((v) => J.t(v) ? (!J.eq(J.attr(ns_0, "adapter_invocation_site"), "role_header")) : v)(((v) => J.t(v) ? (J.eq(J.attr(ns_0, "alora_target_idx"), J.neg(1))) : v)(((v) => J.t(v) ? (J.eq(J.attr(ns_0, "adapter_type"), "alora")) : v)(J.attr(ns_0, "adapter_token")))))) {
    out.push(J.str(J.attr(ns_0, "adapter_token")));
    J.setattr(ns_0, "skip_next_role_marker", true);
  }
  if (J.t(add_generation_prompt_0)) {
    if (J.t(J.attr(ns_0, "skip_next_role_marker"))) {
      J.setattr(ns_0, "skip_next_role_marker", false);
    } else {
      out.push(J.str("<|start_of_role|>"));
    }
    out.push(J.str("assistant<|end_of_role|>"));
  }
  return J.join(out);
}
