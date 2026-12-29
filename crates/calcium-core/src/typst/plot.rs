use super::*;

impl Renderer {
    /// One sampled plot as a lilaq diagram, centred on the page. Swept
    /// curves draw as bare lines; literal data keeps its markers. Labels
    /// appear once there is more than one series to tell apart, typeset
    /// through the same math renderer as everything else.
    pub(super) fn lilaq(&self, plot: &crate::plot::Plot) -> String {
        let mut out = String::from("#align(center, lq.diagram(\n");
        if let Some(x) = &plot.x_label {
            let math = self.expr(&parse_expr(x), Prec::Lowest);
            // The sweep's unit rides along in parentheses — `t (s)` — and
            // the math renderer already dresses unit names in fancy-units.
            match &plot.x_unit {
                Some(unit) => {
                    let unit = self.expr(&parse_expr(unit), Prec::Lowest);
                    out.push_str(&format!("  xlabel: [${math}$ (${unit}$)],\n"));
                }
                None => out.push_str(&format!("  xlabel: ${math}$,\n")),
            }
        }
        // The unit an `in` conversion asked for is the vertical axis.
        if let Some(unit) = &plot.y_unit {
            let unit = self.expr(&parse_expr(unit), Prec::Lowest);
            out.push_str(&format!("  ylabel: ${unit}$,\n"));
        }
        let labeled = plot.series.len() > 1;
        for series in &plot.series {
            let coordinate = |pick: fn(&(f64, f64)) -> f64| {
                series
                    .points
                    .iter()
                    .map(|p| crate::plot::format_point(pick(p)))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            out.push_str("  lq.plot(\n    (");
            out.push_str(&coordinate(|p| p.0));
            out.push_str("),\n    (");
            out.push_str(&coordinate(|p| p.1));
            out.push_str("),\n");
            if series.swept {
                out.push_str("    mark: none,\n");
            }
            if labeled {
                let math = self.expr(&parse_expr(&series.label), Prec::Lowest);
                out.push_str(&format!("    label: ${math}$,\n"));
            }
            out.push_str("  ),\n");
        }
        out.push_str("))");
        out
    }
}
