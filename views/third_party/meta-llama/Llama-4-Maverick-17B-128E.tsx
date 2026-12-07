// Converted from the chat template of meta-llama/Llama-4-Maverick-17B-128E by tools/jinja2tsx.py. Regenerate it; do not edit.
import { J } from "../../common/jinja.tsx";

export default function Main(ctx) {
  const out = [];
  let tools_0 = ctx["tools"] ?? null;
  let tools_in_user_message_0 = ctx["tools_in_user_message"];
  let date_string_0 = ctx["date_string"];
  let system_message_0 = ctx["system_message"];
  let messages_0 = ctx["messages"];
  let user_supplied_system_message_0 = ctx["user_supplied_system_message"];
  let first_user_message_0 = ctx["first_user_message"];
  let bos_token_0 = ctx["bos_token"];
  let custom_tools_0 = ctx["custom_tools"];
  let add_generation_prompt_0 = ctx["add_generation_prompt"];
  out.push(J.str(bos_token_0));
  if (J.t((custom_tools_0 !== undefined))) {
    tools_0 = custom_tools_0;
  }
  if (J.t(!J.t((tools_in_user_message_0 !== undefined)))) {
    tools_in_user_message_0 = true;
  }
  if (J.t(!J.t((date_string_0 !== undefined)))) {
    if (J.t((J.strftime_now !== undefined))) {
      date_string_0 = J.call(J.strftime_now, "%d %b %Y");
    } else {
      date_string_0 = "26 Jul 2024";
    }
  }
  if (J.t(!J.t((tools_0 !== undefined)))) {
    tools_0 = null;
  }
  if (J.t((J.eq(J.item(J.item(messages_0, 0), "role"), "system")))) {
    if (J.t(J.test("string", J.item(J.item(messages_0, 0), "content")))) {
      system_message_0 = J.filter("trim", J.item(J.item(messages_0, 0), "content"));
    } else {
      system_message_0 = J.filter("trim", J.item(J.item(J.item(J.item(messages_0, 0), "content"), 0), "text"));
    }
    messages_0 = J.slice(messages_0, 1, undefined, undefined);
    user_supplied_system_message_0 = true;
  } else {
    system_message_0 = "";
    user_supplied_system_message_0 = false;
  }
  if (J.t(user_supplied_system_message_0)) {
    out.push(J.str("<|header_start|>system<|header_end|>\n\n"));
    if (J.t(!J.t((tools_0 === null)))) {
      out.push(J.str("Environment: ipython\n"));
    }
    if (J.t(((v) => J.t(v) ? !J.t(tools_in_user_message_0) : v)(!J.t((tools_0 === null))))) {
      out.push(J.str("You have access to the following functions. To call a function, please respond with JSON for a function call."), J.str("Respond in the format {\"name\": function name, \"parameters\": dictionary of argument name and its value}."), J.str("Do not use variables.\n\n"));
      {
        let _items1 = J.iter(tools_0);
        const _loop1 = J.loop(_items1);
        for (let _i1 = 0; _i1 < _items1.length; _i1++) {
          _loop1.index0 = _i1; const _it1 = _items1[_i1]; let t_1 = _it1;
          out.push(J.str(J.filter("tojson", t_1, J.kw({"indent": 4}))), J.str("\n\n"));
        }
      }
    }
    out.push(J.str(system_message_0), J.str("<|eot|>"));
  }
  if (J.t(((v) => J.t(v) ? !J.t((tools_0 === null)) : v)(tools_in_user_message_0))) {
    if (J.t((!J.eq(J.filter("length", messages_0), 0)))) {
      first_user_message_0 = J.filter("trim", J.item(J.item(messages_0, 0), "content"));
      messages_0 = J.slice(messages_0, 1, undefined, undefined);
    } else {
      out.push(J.str(J.call(J.raise_exception, "Cannot put tools in the first user message when there's no first user message!")));
    }
    out.push(J.str("<|header_start|>user<|header_end|>\n\n"), J.str("Given the following functions, please respond with a JSON for a function call "), J.str("with its proper arguments that best answers the given prompt.\n\n"), J.str("Respond in the format {\"name\": function name, \"parameters\": dictionary of argument name and its value}."), J.str("Do not use variables.\n\n"));
    {
      let _items2 = J.iter(tools_0);
      const _loop2 = J.loop(_items2);
      for (let _i2 = 0; _i2 < _items2.length; _i2++) {
        _loop2.index0 = _i2; const _it2 = _items2[_i2]; let t_2 = _it2;
        out.push(J.str(J.filter("tojson", t_2, J.kw({"indent": 4}))), J.str("\n\n"));
      }
    }
    out.push(J.str(J.add(first_user_message_0, "<|eot|>")));
  }
  {
    let _items3 = J.iter(messages_0);
    const _loop3 = J.loop(_items3);
    for (let _i3 = 0; _i3 < _items3.length; _i3++) {
      _loop3.index0 = _i3; const _it3 = _items3[_i3]; let message_3 = _it3;
      if (J.t(!J.t(((v) => J.t(v) ? v : (J.has("tool_calls", message_3)))(((v) => J.t(v) ? v : (J.eq(J.attr(message_3, "role"), "tool")))((J.eq(J.attr(message_3, "role"), "ipython"))))))) {
        out.push(J.str(J.add(J.add("<|header_start|>", J.item(message_3, "role")), "<|header_end|>\n\n")));
        if (J.t(J.test("string", J.item(message_3, "content")))) {
          out.push(J.str(J.item(message_3, "content")));
        } else {
          {
            let _items4 = J.iter(J.item(message_3, "content"));
            const _loop4 = J.loop(_items4);
            for (let _i4 = 0; _i4 < _items4.length; _i4++) {
              _loop4.index0 = _i4; const _it4 = _items4[_i4]; let content_4 = _it4;
              if (J.t((J.eq(J.item(content_4, "type"), "image")))) {
                out.push(J.str("<|image|>"));
              } else if (J.t((J.eq(J.item(content_4, "type"), "text")))) {
                out.push(J.str(J.item(content_4, "text")));
              }
            }
          }
        }
        out.push(J.str("<|eot|>"));
      } else if (J.t(((v) => J.t(v) ? (J.gt(J.filter("length", J.attr(message_3, "tool_calls")), 0)) : v)((J.has("tool_calls", message_3))))) {
        out.push(J.str("<|header_start|>assistant<|header_end|>\n\n"), J.str("<|python_start|>"));
        if (J.t(J.test("string", J.item(message_3, "content")))) {
          out.push(J.str(J.item(message_3, "content")));
        } else {
          {
            let _items5 = J.iter(J.item(message_3, "content"));
            const _loop5 = J.loop(_items5);
            for (let _i5 = 0; _i5 < _items5.length; _i5++) {
              _loop5.index0 = _i5; const _it5 = _items5[_i5]; let content_5 = _it5;
              if (J.t((J.eq(J.item(content_5, "type"), "image")))) {
                out.push(J.str("<|image|>"));
              } else if (J.t((J.eq(J.item(content_5, "type"), "text")))) {
                out.push(J.str(J.item(content_5, "text")));
              }
            }
          }
        }
        out.push(J.str("<|python_end|>"));
        {
          let _items6 = J.iter(J.attr(message_3, "tool_calls"));
          const _loop6 = J.loop(_items6);
          for (let _i6 = 0; _i6 < _items6.length; _i6++) {
            _loop6.index0 = _i6; const _it6 = _items6[_i6]; let tool_call_6 = _it6;
            out.push(J.str(J.add(J.add("{\"name\": \"", J.attr(J.attr(tool_call_6, "function"), "name")), "\", ")), J.str("\"parameters\": "), J.str(J.filter("tojson", J.attr(J.attr(tool_call_6, "function"), "arguments"))), J.str("}"));
          }
        }
        out.push(J.str("<|eot|>"));
      } else if (J.t(((v) => J.t(v) ? v : (J.eq(J.attr(message_3, "role"), "ipython")))((J.eq(J.attr(message_3, "role"), "tool"))))) {
        out.push(J.str("<|header_start|>ipython<|header_end|>\n\n"));
        if (J.t(((v) => J.t(v) ? v : J.test("iterable", J.attr(message_3, "content")))(J.test("mapping", J.attr(message_3, "content"))))) {
          out.push(J.str(J.filter("tojson", J.attr(message_3, "content"))));
        } else {
          out.push(J.str(J.attr(message_3, "content")));
        }
        out.push(J.str("<|eot|>"));
      }
    }
  }
  if (J.t(add_generation_prompt_0)) {
    out.push(J.str("<|header_start|>assistant<|header_end|>\n\n"));
  }
  return out.join("");
}
