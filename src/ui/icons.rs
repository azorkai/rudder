//! Small line icons drawn with the egui painter (no icon font, no image assets, no license to
//! carry). Every icon lives in a 16 x 16 box and is stroked in the color it is given.

use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, pos2};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Icon {
    Overview,
    Nodes,
    Namespaces,
    Events,
    Pods,
    Deployments,
    StatefulSets,
    DaemonSets,
    ReplicaSets,
    Jobs,
    CronJobs,
    Services,
    Ingresses,
    ConfigMaps,
    Secrets,
    Claims,
    Volumes,
    Forwards,
    Custom,
    Search,
    Close,
    Sun,
    Moon,
}

/// Icon of a built-in kind by its plural name; unknown kinds get the generic diamond.
pub fn for_kind(plural: &str) -> Icon {
    match plural {
        "nodes" => Icon::Nodes,
        "namespaces" => Icon::Namespaces,
        "events" => Icon::Events,
        "pods" => Icon::Pods,
        "deployments" => Icon::Deployments,
        "statefulsets" => Icon::StatefulSets,
        "daemonsets" => Icon::DaemonSets,
        "replicasets" => Icon::ReplicaSets,
        "jobs" => Icon::Jobs,
        "cronjobs" => Icon::CronJobs,
        "services" => Icon::Services,
        "ingresses" => Icon::Ingresses,
        "configmaps" => Icon::ConfigMaps,
        "secrets" => Icon::Secrets,
        "persistentvolumeclaims" => Icon::Claims,
        "persistentvolumes" => Icon::Volumes,
        _ => Icon::Custom,
    }
}

/// Paint `icon` centered on `center`, `size` points wide.
pub fn paint(painter: &Painter, center: Pos2, size: f32, icon: Icon, color: Color32) {
    let k = size / 16.0;
    let at = |x: f32, y: f32| pos2(center.x + x * k, center.y + y * k);
    let stroke = Stroke::new((1.4 * k).max(1.1), color);
    let line = |pts: &[(f32, f32)]| {
        painter.add(Shape::line(
            pts.iter().map(|&(x, y)| at(x, y)).collect(),
            stroke,
        ));
    };
    let closed = |pts: &[(f32, f32)]| {
        painter.add(Shape::closed_line(
            pts.iter().map(|&(x, y)| at(x, y)).collect(),
            stroke,
        ));
    };
    let rect = |x0: f32, y0: f32, x1: f32, y1: f32, r: f32| {
        painter.rect_stroke(
            Rect::from_min_max(at(x0, y0), at(x1, y1)),
            r * k,
            stroke,
            StrokeKind::Middle,
        );
    };
    let circle = |x: f32, y: f32, r: f32| {
        painter.circle_stroke(at(x, y), r * k, stroke);
    };
    let dot = |x: f32, y: f32, r: f32| {
        painter.circle_filled(at(x, y), r * k, color);
    };
    // Points of an arc around (cx, cy), angles in degrees (0 = right, 90 = down).
    let arc = |cx: f32, cy: f32, rx: f32, ry: f32, a0: f32, a1: f32| -> Vec<(f32, f32)> {
        (0..=14)
            .map(|i| {
                let a = (a0 + (a1 - a0) * i as f32 / 14.0).to_radians();
                (cx + rx * a.cos(), cy + ry * a.sin())
            })
            .collect()
    };

    match icon {
        Icon::Overview => {
            rect(-6.0, -6.0, -1.0, -1.0, 1.5);
            rect(1.0, -6.0, 6.0, -1.0, 1.5);
            rect(-6.0, 1.0, -1.0, 6.0, 1.5);
            rect(1.0, 1.0, 6.0, 6.0, 1.5);
        }
        Icon::Nodes => {
            rect(-6.5, -6.0, 6.5, -1.0, 1.5);
            rect(-6.5, 1.0, 6.5, 6.0, 1.5);
            dot(-3.5, -3.5, 0.9);
            dot(-3.5, 3.5, 0.9);
        }
        Icon::Namespaces => {
            line(&[(-6.0, -2.5), (-6.0, -6.0), (-2.5, -6.0)]);
            line(&[(2.5, -6.0), (6.0, -6.0), (6.0, -2.5)]);
            line(&[(6.0, 2.5), (6.0, 6.0), (2.5, 6.0)]);
            line(&[(-2.5, 6.0), (-6.0, 6.0), (-6.0, 2.5)]);
        }
        Icon::Events => {
            line(&[
                (1.5, -7.0),
                (-4.5, 1.0),
                (0.0, 1.0),
                (-1.5, 7.0),
                (4.5, -1.5),
                (0.0, -1.5),
                (1.5, -7.0),
            ]);
        }
        Icon::Pods => {
            closed(&[
                (0.0, -7.0),
                (6.0, -3.5),
                (6.0, 3.5),
                (0.0, 7.0),
                (-6.0, 3.5),
                (-6.0, -3.5),
            ]);
            dot(0.0, 0.0, 1.6);
        }
        Icon::Deployments => {
            closed(&[(0.0, -6.5), (6.5, -3.0), (0.0, 0.5), (-6.5, -3.0)]);
            line(&[(-6.5, 0.5), (0.0, 4.0), (6.5, 0.5)]);
            line(&[(-6.5, 4.0), (0.0, 7.5), (6.5, 4.0)]);
        }
        Icon::StatefulSets => {
            rect(-6.0, -6.0, 6.0, -2.5, 1.5);
            rect(-6.0, 2.5, 6.0, 6.0, 1.5);
            dot(-3.0, -4.25, 0.8);
            dot(-3.0, 4.25, 0.8);
            line(&[(0.0, -2.5), (0.0, 2.5)]);
        }
        Icon::DaemonSets => {
            circle(0.0, 0.0, 6.5);
            dot(0.0, 0.0, 2.2);
        }
        Icon::ReplicaSets => {
            rect(-6.5, -6.5, 1.5, 1.5, 1.5);
            rect(-1.5, -1.5, 6.5, 6.5, 1.5);
        }
        Icon::Jobs => {
            circle(0.0, 0.0, 6.5);
            line(&[(-3.0, 0.2), (-0.8, 2.6), (3.2, -2.4)]);
        }
        Icon::CronJobs => {
            circle(0.0, 0.0, 6.5);
            line(&[(0.0, -3.5), (0.0, 0.0), (3.2, 1.8)]);
        }
        Icon::Services => {
            circle(0.0, 0.0, 2.0);
            line(&[(-1.4, -1.4), (-4.6, -4.2)]);
            line(&[(1.4, -1.4), (4.6, -4.2)]);
            line(&[(0.0, 2.0), (0.0, 4.6)]);
            dot(-5.2, -4.8, 1.5);
            dot(5.2, -4.8, 1.5);
            dot(0.0, 5.6, 1.5);
        }
        Icon::Ingresses => {
            line(&[(-7.0, 0.0), (1.5, 0.0)]);
            line(&[(-2.0, -3.5), (1.5, 0.0), (-2.0, 3.5)]);
            line(&[(3.5, -6.5), (6.5, -6.5), (6.5, 6.5), (3.5, 6.5)]);
        }
        Icon::ConfigMaps => {
            rect(-5.0, -6.5, 5.0, 6.5, 1.5);
            line(&[(-2.5, -2.5), (2.5, -2.5)]);
            line(&[(-2.5, 0.5), (2.5, 0.5)]);
            line(&[(-2.5, 3.5), (0.5, 3.5)]);
        }
        Icon::Secrets => {
            rect(-5.5, -1.0, 5.5, 6.5, 1.5);
            let mut shackle = vec![(-3.0, -1.0)];
            shackle.extend(arc(0.0, -3.0, 3.0, 3.0, 180.0, 360.0));
            shackle.push((3.0, -1.0));
            line(&shackle);
            dot(0.0, 2.8, 1.0);
        }
        Icon::Claims => {
            rect(-6.5, -4.5, 6.5, 4.5, 2.0);
            dot(3.5, 0.0, 0.9);
            line(&[(-4.0, 0.0), (0.0, 0.0)]);
        }
        Icon::Volumes => {
            let mut top = arc(0.0, -4.5, 6.0, 2.2, 0.0, 360.0);
            top.push(top[0]);
            line(&top);
            line(&[(-6.0, -4.5), (-6.0, 4.5)]);
            line(&[(6.0, -4.5), (6.0, 4.5)]);
            line(&arc(0.0, 4.5, 6.0, 2.2, 0.0, 180.0));
        }
        Icon::Forwards => {
            line(&[(-6.5, -3.0), (6.0, -3.0)]);
            line(&[(2.5, -6.0), (6.0, -3.0), (2.5, 0.0)]);
            line(&[(6.5, 3.0), (-6.0, 3.0)]);
            line(&[(-2.5, 0.0), (-6.0, 3.0), (-2.5, 6.0)]);
        }
        Icon::Custom => {
            closed(&[(0.0, -7.0), (7.0, 0.0), (0.0, 7.0), (-7.0, 0.0)]);
            dot(0.0, 0.0, 1.6);
        }
        Icon::Search => {
            circle(-1.5, -1.5, 4.8);
            line(&[(2.0, 2.0), (6.5, 6.5)]);
        }
        Icon::Close => {
            line(&[(-4.5, -4.5), (4.5, 4.5)]);
            line(&[(-4.5, 4.5), (4.5, -4.5)]);
        }
        Icon::Sun => {
            circle(0.0, 0.0, 3.2);
            for i in 0..8 {
                let a = (i as f32 * 45.0).to_radians();
                let (c, s) = (a.cos(), a.sin());
                line(&[(c * 5.4, s * 5.4), (c * 7.2, s * 7.2)]);
            }
        }
        Icon::Moon => {
            // A crescent: the outer arc of a big circle and the inner arc of a smaller one.
            let mut pts = arc(0.0, 0.0, 6.5, 6.5, 53.0, 307.0);
            pts.extend(arc(3.6, 0.0, 5.2, 5.2, 273.4, 86.6));
            closed(&pts);
        }
    }
}
