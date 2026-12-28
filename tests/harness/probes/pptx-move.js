// Read-only. All coordinates are relative to the X11 client window.
function (args, editor, win, need) {
  var control = need(editor, "WordControl");
  var slides = need(control, "m_oLogicDocument.Slides");
  if (slides.length !== 5) throw new Error("expected five slides");

  if (args[0] === "points") {
    var frame = win.frameElement.getBoundingClientRect();
    var button = win.document.querySelector(".synch-tip-root .btn-div");
    if (button && button.getClientRects().length) {
      var tip = button.getBoundingClientRect();
      return ["tip", Math.round(frame.left + tip.left + tip.width / 2),
              Math.round(frame.top + tip.top + tip.height / 2)].join(" ");
    }
    var canvas = win.document.getElementById("id_thumbnails").getBoundingClientRect();
    var b = control.Thumbnails.GetThumbnailPagePosition(1);
    var c = control.Thumbnails.GetThumbnailPagePosition(2);
    var x = b.X + b.W / 2;
    var start = b.Y + b.H / 2;
    var end = c.Y + c.H * 0.85;
    if (!(b.W > 0 && x < canvas.width && start > 0 && end > start + 10 && end < canvas.height - 10)) {
      throw new Error("expected visible vertical thumbnails B and C");
    }
    return ["drag", Math.round(frame.left + canvas.left + x),
            Math.round(frame.top + canvas.top + start), Math.round(frame.top + canvas.top + end)].join(" ");
  }

  var shapes = {};
  var comments = [];
  var order = "";
  slides.forEach(function (slide) {
    var tree = slide.cSld.spTree;
    if (tree.length !== 1) throw new Error("expected one shape per slide");
    var label = tree[0].getDocContent().Content[0].GetText().trim();
    if (!/^[ABCDE]$/.test(label) || shapes[label]) throw new Error("unexpected slide");
    order += label;
    shapes[label] = tree[0];
    slide.slideComments.comments.forEach(function (item) {
      comments.push(item.Data.m_sText === "Review B" ? label : "invalid");
    });
  });
  function destination(value) {
    var match = /^ppaction:\/\/hlinksldjumpslide([0-4])$/.exec(value);
    return match ? order[Number(match[1])] : "invalid";
  }
  var link = shapes.A.getCNvProps().hlinkClick;
  var links = shapes.E.getDocContent().Content[0].Content.filter(function (item) {
    return item instanceof win.AscCommonWord.ParaHyperlink;
  });
  var comment = comments.length === 0 ? "missing" : "invalid";
  if (comments.length === 1 && comments[0] === "B") comment = "B";
  var shape = destination(link && link.id);
  var text = links.length === 1 ? destination(links[0].GetValue()) : "invalid";
  return order + " comment=" + comment + " shape=" + shape + " text=" + text;
}
