#set document(
  title: "Omamic Phase 5A Visual Asset Review",
  author: "Omamic Engineering",
)

#let board(imgPath, h) = {
  page(
    width: 950pt,
    height: h * 0.5pt,
    margin: 0pt,
    fill: rgb("#111c18"),
  )[
    #image(imgPath, width: 100%, height: 100%, fit: "contain")
  ]
}

#board("rendered/phase5a-report-00-summary.png", 1280)
#board("rendered/phase5a-report-01-launcher-brand.png", 1720)
#board("rendered/phase5a-report-02-console-phosphor.png", 2260)
#board("rendered/phase5a-report-03-unpaired-schematic.png", 2220)
#board("rendered/phase5a-report-04-restored-idle-qa.png", 1920)
