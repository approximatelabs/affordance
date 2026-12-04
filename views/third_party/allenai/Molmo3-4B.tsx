// Converted from the chat template of allenai/Molmo3-4B by tools/jinja2tsx.py. Regenerate it; do not edit.
import { J } from "../../common/jinja.tsx";

export default function Main(ctx) {
  const out = [];
  let counts_0 = ctx["counts"];
  let messages_0 = ctx["messages"];
  let text_0 = ctx["text"];
  let coords_0 = ctx["coords"];
  let tag_0 = ctx["tag"];
  let add_generation_prompt_0 = ctx["add_generation_prompt"];
  counts_0 = J.call(J.namespace, J.kw({"images": 0, "image": 0}));
  {
    let _items1 = J.iter(messages_0);
    const _loop1 = J.loop(_items1);
    for (let _i1 = 0; _i1 < _items1.length; _i1++) {
      _loop1.index0 = _i1; const _it1 = _items1[_i1]; let message_1 = _it1;
      if (J.t(!J.t(J.test("string", J.item(message_1, "content"))))) {
        {
          let _items2 = J.iter(J.item(message_1, "content"));
          const _loop2 = J.loop(_items2);
          for (let _i2 = 0; _i2 < _items2.length; _i2++) {
            _loop2.index0 = _i2; const _it2 = _items2[_i2]; let item_2 = _it2;
            if (J.t((J.eq(J.item(item_2, "type"), "image")))) {
              J.setattr(counts_0, "images", J.add(J.attr(counts_0, "images"), 1));
            }
          }
        }
      }
    }
  }
  {
    let _items3 = J.iter(messages_0);
    const _loop3 = J.loop(_items3);
    for (let _i3 = 0; _i3 < _items3.length; _i3++) {
      _loop3.index0 = _i3; const _it3 = _items3[_i3]; let message_3 = _it3;
      let text_4 = text_0;
      if (J.t(((v) => J.t(v) ? v : (!J.has(J.item(message_3, "role"), ["user", "assistant"])))((!J.eq((J.eq(J.item(message_3, "role"), "user")), (J.eq(J.mod(J.attr(_loop3, "index0"), 2), 0))))))) {
        out.push(J.str(J.call(J.raise_exception, "Conversation roles must alternate user/assistant/user/assistant/...")));
      }
      text_4 = J.call(J.namespace, J.kw({"value": ""}));
      if (J.t(J.test("string", J.item(message_3, "content")))) {
        J.setattr(text_4, "value", J.item(message_3, "content"));
      } else {
        {
          let _items4 = J.iter(J.item(message_3, "content"));
          const _loop4 = J.loop(_items4);
          for (let _i4 = 0; _i4 < _items4.length; _i4++) {
            _loop4.index0 = _i4; const _it4 = _items4[_i4]; let item_5 = _it4;
            let coords_6 = coords_0;
            let tag_7 = tag_0;
            if (J.t((J.eq(J.item(item_5, "type"), "image")))) {
              J.setattr(counts_0, "image", J.add(J.attr(counts_0, "image"), 1));
              if (J.t((J.gt(J.attr(counts_0, "images"), 1)))) {
                J.setattr(text_4, "value", J.add(J.add(J.attr(text_4, "value"), "Image "), J.filter("string", J.attr(counts_0, "image"))));
              }
              J.setattr(text_4, "value", J.add(J.attr(text_4, "value"), "<|image|>"));
            } else if (J.t((J.eq(J.item(item_5, "type"), "video")))) {
              J.setattr(text_4, "value", J.add(J.attr(text_4, "value"), "<|video|>"));
            } else if (J.t((J.eq(J.item(item_5, "type"), "text")))) {
              if (J.t(((v) => J.t(v) ? J.item(item_5, "style") : v)((J.item(item_5, "style") !== undefined)))) {
                J.setattr(text_4, "value", J.add(J.add(J.add(J.attr(text_4, "value"), J.item(item_5, "style")), ": "), J.item(item_5, "text")));
              } else {
                J.setattr(text_4, "value", J.add(J.attr(text_4, "value"), J.item(item_5, "text")));
              }
            } else if (J.t((J.eq(J.item(item_5, "type"), "points")))) {
              coords_6 = J.call(J.namespace, J.kw({"value": ""}));
              {
                let _items5 = J.iter(J.item(item_5, "coordinates"));
                const _loop5 = J.loop(_items5);
                for (let _i5 = 0; _i5 < _items5.length; _i5++) {
                  _loop5.index0 = _i5; const _it5 = _items5[_i5]; let coordinate_8 = _it5;
                  J.setattr(coords_6, "value", J.add(J.add(J.attr(coords_6, "value"), "<|POINT_PATCH|><|POINT_SUBPATCH|><|POINT_LOC|>"), J.filter("string", J.attr(_loop5, "index"))));
                }
              }
              tag_7 = J.add(J.add("<points coords=\"", J.attr(coords_6, "value")), "<|POINT_PATCH|>\"");
              if (J.t(((v) => J.t(v) ? J.item(item_5, "label") : v)((J.item(item_5, "label") !== undefined)))) {
                J.setattr(text_4, "value", J.add(J.add(J.add(J.add(J.attr(text_4, "value"), tag_7), ">"), J.item(item_5, "label")), "</points>"));
              } else {
                J.setattr(text_4, "value", J.add(J.add(J.attr(text_4, "value"), tag_7), "/>"));
              }
            }
          }
        }
      }
      if (J.t((J.eq(J.item(message_3, "role"), "user")))) {
        if (J.t(!J.t(J.attr(_loop3, "first")))) {
          out.push(J.str("<|im_end|>\n"));
        }
        out.push(J.str(J.add(J.add("<|im_start|>user\n", J.attr(text_4, "value")), "<|im_end|>\n")));
      } else {
        out.push(J.str(J.add("<|im_start|>assistant\n", J.attr(text_4, "value"))));
      }
    }
  }
  if (J.t(add_generation_prompt_0)) {
    out.push(J.str("<|im_start|>assistant\n"));
  }
  return out.join("");
}
