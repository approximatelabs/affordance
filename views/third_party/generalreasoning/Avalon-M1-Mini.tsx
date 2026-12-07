// Converted from the chat template of GeneralReasoning/Avalon-M1-Mini by tools/jinja2tsx.py. Regenerate it; do not edit.
import { J } from "../../common/jinja.tsx";

export default function Main(ctx) {
  const out = [];
  let tools_0 = ctx["tools"] ?? null;
  let fn_0 = ctx["fn"];
  let messages_0 = ctx["messages"];
  let role_0 = ctx["role"];
  let add_generation_prompt_0 = ctx["add_generation_prompt"];
  if (J.t(tools_0)) {
    out.push(J.str("<|im_start|>system\n"), J.str("You may call one or more functions to assist with the user query.\n\nYou are provided with function signatures within <tools></tools> XML tags:\n<tools>\n"));
    {
      let _items1 = J.iter(tools_0);
      const _loop1 = J.loop(_items1);
      for (let _i1 = 0; _i1 < _items1.length; _i1++) {
        _loop1.index0 = _i1; const _it1 = _items1[_i1]; let tool_1 = _it1;
        let fn_2 = fn_0;
        fn_2 = (J.t((J.attr(tool_1, "function") !== undefined)) ? J.attr(tool_1, "function") : tool_1);
        out.push(J.str(J.filter("tojson", ({"name": (J.t((J.attr(fn_2, "name") !== undefined)) ? J.attr(fn_2, "name") : ""), "description": (J.t((J.attr(fn_2, "description") !== undefined)) ? J.attr(fn_2, "description") : ""), "parameters": (J.t((J.attr(fn_2, "parameters") !== undefined)) ? J.attr(fn_2, "parameters") : ({}))}), J.kw({"ensure_ascii": true}))));
        if (J.t(!J.t(J.attr(_loop1, "last")))) {
          out.push(J.str("\n"));
        }
      }
    }
    out.push(J.str("\n</tools>\n\nFor each function call, return the function call within <tool_call></tool_call> XML tags using the following format:\n<tool_call>\n<function=function_name>\n<parameter=param_name>param_value</parameter>\n</function>\n</tool_call>"), J.str("<|im_end|>\n"));
  }
  {
    let _items2 = J.iter(messages_0);
    const _loop2 = J.loop(_items2);
    for (let _i2 = 0; _i2 < _items2.length; _i2++) {
      _loop2.index0 = _i2; const _it2 = _items2[_i2]; let message_3 = _it2;
      let role_4 = role_0;
      role_4 = (J.t((J.eq(J.attr(message_3, "role"), "tool"))) ? "user" : J.attr(message_3, "role"));
      out.push(J.str(J.add(J.add("<|im_start|>", role_4), "\n")));
      if (J.t(((v) => J.t(v) ? J.attr(message_3, "reasoning_content") : v)((J.attr(message_3, "reasoning_content") !== undefined)))) {
        out.push(J.str(J.add(J.add("<think>\n", J.attr(message_3, "reasoning_content")), "\n</think>\n")));
      }
      if (J.t(J.attr(message_3, "content"))) {
        out.push(J.str(J.attr(message_3, "content")));
      }
      if (J.t(J.attr(message_3, "tool_calls"))) {
        {
          let _items3 = J.iter(J.attr(message_3, "tool_calls"));
          const _loop3 = J.loop(_items3);
          for (let _i3 = 0; _i3 < _items3.length; _i3++) {
            _loop3.index0 = _i3; const _it3 = _items3[_i3]; let tc_5 = _it3;
            let fn_6 = fn_0;
            fn_6 = (J.t((J.attr(tc_5, "function") !== undefined)) ? J.attr(tc_5, "function") : tc_5);
            out.push(J.str(J.add(J.add("<tool_call>\n<function=", J.attr(fn_6, "name")), ">\n")));
            {
              let _items4 = J.iter(J.call(J.attr(J.attr(fn_6, "arguments"), "items")));
              const _loop4 = J.loop(_items4);
              for (let _i4 = 0; _i4 < _items4.length; _i4++) {
                _loop4.index0 = _i4; const _it4 = _items4[_i4]; let [k_7, v_8] = J.unpack(_it4, 2);
                out.push(J.str(J.add(J.add("<parameter=", k_7), ">\n")));
                if (J.t(((v) => J.t(v) ? v : ((v) => J.t(v) ? !J.t(J.test("string", v_8)) : v)(J.test("sequence", v_8)))(J.test("mapping", v_8)))) {
                  out.push(J.str(J.filter("tojson", v_8, J.kw({"ensure_ascii": true}))));
                } else {
                  out.push(J.str(J.filter("string", v_8)));
                }
                out.push(J.str("\n</parameter>\n"));
              }
            }
            out.push(J.str("</function>\n</tool_call>"));
          }
        }
      }
      out.push(J.str("<|im_end|>\n"));
    }
  }
  if (J.t(add_generation_prompt_0)) {
    out.push(J.str("<|im_start|>assistant\n"));
  }
  return out.join("");
}
