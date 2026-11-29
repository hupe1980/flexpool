//! `check-docs`: every problem code the daemons can return has an English and a German page —
//! the `type` URI of a problem document must resolve.

use std::path::Path;

use flexpool_service::problem::ErrorCode;

use crate::Finding;

/// Every missing problem page.
#[must_use]
pub fn check(root: &Path) -> Vec<Finding> {
    let dir = root.join("site").join("content").join("problems");
    let mut findings = Vec::new();
    for code in ErrorCode::ALL {
        for file in [
            format!("{}.md", code.slug()),
            format!("{}.de.md", code.slug()),
        ] {
            if !dir.join(&file).exists() {
                findings.push(Finding {
                    path: Path::new("site/content/problems").join(&file),
                    line: 0,
                    message: format!("problem code `{}` has no page", code.slug()),
                });
            }
        }
    }
    findings
}
