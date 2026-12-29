//! Qatlamga kirish qoidalari. Barcha endpointlar shu bitta funksiyaga tayanadi.

use yergis_core::{Capability, Visibility};

use super::Principal;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Access {
    None,
    View,
    Edit,
}

/// Qaror uchun qatlamdan kerak bo'ladigan ma'lumot.
#[derive(Debug, Clone, Copy)]
pub struct Rules {
    pub visibility: Visibility,
    pub editable: bool,
    /// Foydalanuvchi roliga berilgan ruxsat: `Some(true)` – tahrirlash bilan.
    pub grant: Option<bool>,
}

pub fn access(principal: &Principal, rules: Rules) -> Access {
    let manager = principal.can(Capability::ManageLayers);
    let visible = manager
        || match rules.visibility {
            Visibility::Public => true,
            Visibility::Authenticated => principal.user().is_some(),
            Visibility::Restricted => rules.grant.is_some(),
        };
    if !visible {
        return Access::None;
    }
    let granted = manager || rules.visibility != Visibility::Restricted || rules.grant == Some(true);
    if rules.editable && granted && principal.can(Capability::EditFeatures) {
        Access::Edit
    } else {
        Access::View
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(
        who: Option<&[Capability]>,
        visibility: Visibility,
        editable: bool,
        grant: Option<bool>,
    ) -> Access {
        access(&Principal::for_test(who), Rules { visibility, editable, grant })
    }

    const VIEWER: Option<&[Capability]> = Some(&[]);
    const EDITOR: Option<&[Capability]> = Some(&[Capability::EditFeatures]);
    const PUBLISHER: Option<&[Capability]> = Some(&[Capability::ManageLayers, Capability::EditFeatures]);

    #[test]
    fn guests_only_view_public_layers() {
        assert_eq!(check(None, Visibility::Public, true, None), Access::View);
        assert_eq!(check(None, Visibility::Authenticated, true, None), Access::None);
        assert_eq!(check(None, Visibility::Restricted, true, None), Access::None);
    }

    #[test]
    fn restricted_layers_need_a_grant() {
        assert_eq!(check(EDITOR, Visibility::Restricted, true, None), Access::None);
        assert_eq!(check(EDITOR, Visibility::Restricted, true, Some(false)), Access::View);
        assert_eq!(check(EDITOR, Visibility::Restricted, true, Some(true)), Access::Edit);
        assert_eq!(check(VIEWER, Visibility::Restricted, true, Some(true)), Access::View);
    }

    #[test]
    fn read_only_layers_are_never_editable() {
        assert_eq!(check(PUBLISHER, Visibility::Public, false, None), Access::View);
        assert_eq!(check(PUBLISHER, Visibility::Restricted, true, None), Access::Edit);
    }
}
