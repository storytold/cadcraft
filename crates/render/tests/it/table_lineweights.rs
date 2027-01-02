//! "Plot object lineweights" off reaches the borders of a table, whose cell style sets their
//! lineweight.

use cadcraft_doc::{CellBorder, CellBorders, CellStyle, Common, Drawing, EntityKind, Lineweight, Space, Table, TableStyle};
use cadcraft_render::{DisplayList, Options, build_plot};

#[test]
fn table_borders_lose_their_width_with_lineweights_off() {
    let mut d = Drawing::new_metric();
    let wide = CellBorder { lineweight: Lineweight::Mm100(50), ..CellBorder::default() };
    let borders = CellBorders { top: wide, inside_h: wide, bottom: wide, left: wide, inside_v: wide, right: wide };
    let cell_styles = vec![CellStyle { name: "Data".into(), borders, ..CellStyle::default() }];
    d.table_styles.push(TableStyle { name: "Bold".into(), title: false, header: false, cell_styles, ..TableStyle::metric() });
    let table = Table { style: "Bold".into(), row_heights: vec![10.0; 2], col_widths: vec![40.0; 2], ..Table::default() };
    d.add(&Space::Model, Common::default(), EntityKind::Table(table)).unwrap();
    let plot = |lineweights: bool| build_plot(&d, &Space::Model, &Options { lineweights, ..Options::default() });
    let widths = |l: DisplayList| l.prims.iter().map(|p| p.lw).collect::<Vec<_>>();
    assert!(widths(plot(true)).contains(&0.5), "the border's own width: {:?}", widths(plot(true)));
    let off = widths(plot(false));
    assert!(!off.is_empty() && off.iter().all(|w| *w == 0.0), "{off:?}");
}
