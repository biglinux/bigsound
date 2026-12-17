/* SPDX-License-Identifier: GPL-3.0-or-later */
import QtQuick
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

// A group of related controls, drawn with the theme's own colors.
Rectangle {
    id: card

    default property alias content: column.data

    implicitHeight: column.implicitHeight + Kirigami.Units.largeSpacing * 2
    radius: Kirigami.Units.cornerRadius
    color: Qt.alpha(Kirigami.Theme.textColor, 0.04)
    border.width: 1
    border.color: Qt.alpha(Kirigami.Theme.textColor, 0.12)

    ColumnLayout {
        id: column
        x: Kirigami.Units.largeSpacing
        y: Kirigami.Units.largeSpacing
        width: card.width - Kirigami.Units.largeSpacing * 2
        spacing: Kirigami.Units.smallSpacing
    }
}
