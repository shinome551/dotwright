use super::*;
use crate::color::Color;
use crate::project::Project;

const R: Color = Color::rgb(255, 0, 0);
const B: Color = Color::rgb(0, 0, 255);

fn draw_marker(p: &mut Project, color: Color) {
    let before = p.take_snapshot();
    p.active_layer_mut().pixels[0] = color;
    p.record_history(before);
}

fn marker(p: &Project) -> Color {
    p.active_layer_ref().pixels[0]
}

/// 直近の undo エントリの最初のフレーム内レイヤー差分を返すテストヘルパ。
fn last_layers_delta(p: &Project) -> &LayersDelta {
    let entry = p.history.undo.last().expect("undo entry");
    let FramesDelta::Patch { changes } = &entry.frames else {
        panic!("expected frames patch delta");
    };
    let FrameChange::Modified {
        layers: Some(delta),
        ..
    } = &changes[0]
    else {
        panic!("expected modified frame with layers delta");
    };
    delta
}

/// 直近の undo エントリの最初のレイヤー変更を返すテストヘルパ。
fn last_layer_change(p: &Project) -> &LayerChange {
    let LayersDelta::Patch { changes } = last_layers_delta(p) else {
        panic!("expected patch delta");
    };
    &changes[0]
}

#[test]
fn undo_redo_single_step() {
    let mut p = Project::new(2, 2, None).unwrap();
    draw_marker(&mut p, R);
    draw_marker(&mut p, B);
    assert_eq!(marker(&p), B);
    assert_eq!(p.undo(1).unwrap(), 1);
    assert_eq!(marker(&p), R);
    assert_eq!(p.redo(1).unwrap(), 1);
    assert_eq!(marker(&p), B);
}

#[test]
fn undo_multi_steps_clamps_to_depth() {
    let mut p = Project::new(2, 2, None).unwrap();
    draw_marker(&mut p, R);
    draw_marker(&mut p, B);
    assert_eq!(p.undo(10).unwrap(), 2); // 2回分しかない
    assert_eq!(marker(&p), Color::TRANSPARENT);
    assert_eq!(p.undo(1).unwrap_err().code(), "NOTHING_TO_UNDO");
}

#[test]
fn new_edit_clears_redo() {
    let mut p = Project::new(2, 2, None).unwrap();
    draw_marker(&mut p, R);
    p.undo(1).unwrap();
    draw_marker(&mut p, B);
    assert_eq!(p.redo(1).unwrap_err().code(), "NOTHING_TO_REDO");
}

#[test]
fn history_limit_drops_oldest() {
    let mut p = Project::new(2, 2, None).unwrap();
    p.history.history_limit = 3;
    for i in 0..5 {
        draw_marker(&mut p, Color::rgb(i, 0, 0));
    }
    assert_eq!(p.history.undo.len(), 3);
    assert_eq!(p.undo(10).unwrap(), 3);
    // 最古2件は破棄済みなので (2,0,0) まで(= 3手目の実行前状態)しか戻れない
    assert_eq!(marker(&p), Color::rgb(1, 0, 0));
}

#[test]
fn undo_restores_palette_and_active_layer() {
    let mut p = Project::new(2, 2, None).unwrap();
    let before = p.take_snapshot();
    p.palette_add("black", Color::rgb(0, 0, 0)).unwrap();
    p.add_layer("top", None).unwrap();
    p.record_history(before);
    assert_eq!(p.undo(1).unwrap(), 1);
    assert!(p.palette.is_empty());
    assert_eq!(p.layers.len(), 1);
    assert_eq!(p.active_layer_ref().name, "background");
}

#[test]
fn single_pixel_edit_stores_sparse_delta() {
    let mut p = Project::new(2, 2, None).unwrap();
    draw_marker(&mut p, R);
    let LayerChange::Modified {
        pixels: Some(PixelDelta::Sparse { edits }),
        attrs,
        ..
    } = last_layer_change(&p)
    else {
        panic!("expected sparse pixel delta");
    };
    assert!(attrs.is_none());
    assert_eq!(
        edits,
        &vec![PixelEdit {
            index: 0,
            before: Color::TRANSPARENT,
            after: R
        }]
    );
}

#[test]
fn high_change_ratio_falls_back_to_dense() {
    let mut p = Project::new(2, 2, None).unwrap();
    let before = p.take_snapshot();
    // 4ピクセル中3変更 → 疎表現(12B×3)より全置換(8B×4)側の閾値を超える
    for i in 0..3 {
        p.active_layer_mut().pixels[i] = R;
    }
    p.record_history(before);
    assert!(matches!(
        last_layer_change(&p),
        LayerChange::Modified {
            pixels: Some(PixelDelta::Dense { .. }),
            ..
        }
    ));
    p.undo(1).unwrap();
    assert_eq!(p.active_layer_ref().pixels, vec![Color::TRANSPARENT; 4]);
    p.redo(1).unwrap();
    assert_eq!(p.active_layer_ref().pixels[2], R);
}

#[test]
fn no_op_edit_records_empty_entry() {
    let mut p = Project::new(2, 2, None).unwrap();
    let before = p.take_snapshot();
    p.record_history(before); // 変更なしでも1ステップとして数える(従来動作と同じ)
    assert_eq!(p.history.undo.len(), 1);
    assert_eq!(p.undo(1).unwrap(), 1);
    assert_eq!(marker(&p), Color::TRANSPARENT);
}

#[test]
fn layer_remove_undo_restores_position() {
    let mut p = Project::new(2, 2, None).unwrap();
    let before = p.take_snapshot();
    p.add_layer("mid", None).unwrap();
    p.add_layer("top", None).unwrap();
    p.record_history(before);
    let before = p.take_snapshot();
    p.remove_layer("mid").unwrap();
    p.record_history(before);
    assert_eq!(p.layers.len(), 2);
    p.undo(1).unwrap();
    let names: Vec<&str> = p.layers.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names, ["background", "mid", "top"]);
    p.redo(1).unwrap();
    let names: Vec<&str> = p.layers.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names, ["background", "top"]);
}

#[test]
fn merge_undo_restores_source_layer_and_pixels() {
    let mut p = Project::new(2, 2, None).unwrap();
    let before = p.take_snapshot();
    p.add_layer("top", None).unwrap();
    p.record_history(before);
    let before = p.take_snapshot();
    p.layers[1].pixels[0] = R;
    p.record_history(before);
    let before = p.take_snapshot();
    p.merge_layer("top", "background").unwrap();
    p.record_history(before);
    assert_eq!(p.layers.len(), 1);
    assert_eq!(p.layers[0].pixels[0], R);
    p.undo(1).unwrap();
    assert_eq!(p.layers.len(), 2);
    assert_eq!(p.layers[0].pixels[0], Color::TRANSPARENT);
    assert_eq!(p.layers[1].pixels[0], R);
    assert_eq!(p.active_layer_ref().name, "top");
}

#[test]
fn attr_only_change_diffs_attrs() {
    let mut p = Project::new(2, 2, None).unwrap();
    let before = p.take_snapshot();
    p.set_layer_visible("background", false).unwrap();
    p.record_history(before);
    let LayerChange::Modified {
        attrs: Some(_),
        pixels: None,
        ..
    } = last_layer_change(&p)
    else {
        panic!("expected attrs-only change");
    };
    p.undo(1).unwrap();
    assert!(p.layers[0].visible);
}

#[test]
fn reorder_falls_back_to_replace() {
    let mut p = Project::new(2, 2, None).unwrap();
    let before = p.take_snapshot();
    p.add_layer("top", None).unwrap();
    p.record_history(before);
    // 現行コマンドにはないレイヤー並べ替えを直接シミュレートする
    let before = p.take_snapshot();
    p.layers.swap(0, 1);
    p.record_history(before);
    assert!(matches!(last_layers_delta(&p), LayersDelta::Replace { .. }));
    p.undo(1).unwrap();
    assert_eq!(p.layers[0].name, "background");
    p.redo(1).unwrap();
    assert_eq!(p.layers[0].name, "top");
}

#[test]
fn corrupt_entry_fails_without_side_effects() {
    let mut p = Project::new(2, 2, None).unwrap();
    draw_marker(&mut p, R);
    // 存在しないレイヤー id を指す破損エントリを注入
    p.history.undo.push(HistoryEntry {
        frames: FramesDelta::Patch {
            changes: vec![FrameChange::Modified {
                id: 0,
                duration_ms: None,
                active_layer: None,
                layers: Some(LayersDelta::Patch {
                    changes: vec![LayerChange::Modified {
                        id: 99,
                        depth: None,
                        attrs: None,
                        pixels: None,
                    }],
                }),
            }],
        },
        active_frame: None,
        palette: None,
    });
    let err = p.undo(1).unwrap_err();
    assert_eq!(err.code(), "INVALID_FORMAT");
    // 状態は無変更のまま、エントリも失われない
    assert_eq!(marker(&p), R);
    assert_eq!(p.history.undo.len(), 2);
}

#[test]
fn checkpoint_save_restore_and_undo_of_restore() {
    let mut p = Project::new(2, 2, None).unwrap();
    draw_marker(&mut p, R);
    p.checkpoint_save("cp").unwrap();
    draw_marker(&mut p, B);
    p.checkpoint_restore("cp").unwrap();
    assert_eq!(marker(&p), R);
    // restore 自体を undo できる
    p.undo(1).unwrap();
    assert_eq!(marker(&p), B);
    assert_eq!(
        p.checkpoint_restore("nope").unwrap_err().code(),
        "UNKNOWN_CHECKPOINT"
    );
}

#[test]
fn checkpoints_not_consumed_by_restore() {
    let mut p = Project::new(2, 2, None).unwrap();
    p.checkpoint_save("cp").unwrap();
    draw_marker(&mut p, R);
    p.checkpoint_restore("cp").unwrap();
    draw_marker(&mut p, B);
    p.checkpoint_restore("cp").unwrap(); // 2回目も使える
    assert_eq!(marker(&p), Color::TRANSPARENT);
}

#[test]
fn frame_add_and_remove_undo_redo() {
    let mut p = Project::new(2, 2, None).unwrap();
    draw_marker(&mut p, R);
    let before = p.take_snapshot();
    p.frame_add(None, None, None).unwrap();
    p.record_history(before);
    draw_marker(&mut p, B);
    assert_eq!(p.frames.len(), 2);
    // フレーム2の描画 → フレーム追加 の順に戻る
    p.undo(2).unwrap();
    assert_eq!(p.frames.len(), 1);
    assert_eq!(p.active_frame_index(), 0);
    assert_eq!(marker(&p), R);
    // redo で追加と描画が復元される
    p.redo(2).unwrap();
    assert_eq!(p.frames.len(), 2);
    assert_eq!(p.active_frame_index(), 1);
    assert_eq!(marker(&p), B);
    // 追加系の差分は FrameChange::Added になっている
    let entry = &p.history.undo[p.history.undo.len() - 2];
    let FramesDelta::Patch { changes } = &entry.frames else {
        panic!("expected frames patch");
    };
    assert!(matches!(changes[0], FrameChange::Added { index: 1, .. }));
}

#[test]
fn frame_remove_undo_restores_pixels() {
    let mut p = Project::new(2, 2, None).unwrap();
    draw_marker(&mut p, R);
    let before = p.take_snapshot();
    p.frame_add(None, Some(0), None).unwrap();
    p.record_history(before);
    let before = p.take_snapshot();
    p.frame_remove(0).unwrap();
    p.record_history(before);
    assert_eq!(p.frames.len(), 1);
    p.undo(1).unwrap();
    assert_eq!(p.frames.len(), 2);
    assert_eq!(p.frames[0].layers[0].pixels[0], R);
}

#[test]
fn frame_move_falls_back_to_replace_and_undoes() {
    let mut p = Project::new(2, 2, None).unwrap();
    draw_marker(&mut p, R); // frame 0 に印
    let before = p.take_snapshot();
    p.frame_add(None, None, None).unwrap();
    p.record_history(before);
    let before = p.take_snapshot();
    p.frame_move(0, 1).unwrap();
    p.record_history(before);
    assert!(matches!(
        p.history.undo.last().unwrap().frames,
        FramesDelta::Replace { .. }
    ));
    assert_eq!(p.frames[1].layers[0].pixels[0], R);
    p.undo(1).unwrap();
    assert_eq!(p.frames[0].layers[0].pixels[0], R);
    p.redo(1).unwrap();
    assert_eq!(p.frames[1].layers[0].pixels[0], R);
}

#[test]
fn frame_duration_and_select_diff_as_modified() {
    let mut p = Project::new(2, 2, None).unwrap();
    let before = p.take_snapshot();
    p.frame_set_duration(None, 250).unwrap();
    p.record_history(before);
    let FramesDelta::Patch { changes } = &p.history.undo.last().unwrap().frames else {
        panic!("expected frames patch");
    };
    assert!(matches!(
        changes[0],
        FrameChange::Modified {
            duration_ms: Some(FieldChange {
                before: 100,
                after: 250
            }),
            active_layer: None,
            layers: None,
            ..
        }
    ));
    p.undo(1).unwrap();
    assert_eq!(p.duration_ms, 100);
    // frame select は active_frame の FieldChange として記録される
    let before = p.take_snapshot();
    p.frame_add(None, None, None).unwrap();
    p.record_history(before);
    let before = p.take_snapshot();
    p.frame_select(0).unwrap();
    p.record_history(before);
    let entry = p.history.undo.last().unwrap();
    assert!(matches!(entry.frames, FramesDelta::Patch { ref changes } if changes.is_empty()));
    assert_eq!(
        entry.active_frame,
        Some(FieldChange {
            before: 1,
            after: 0
        })
    );
    p.undo(1).unwrap();
    assert_eq!(p.active_frame_index(), 1);
}

#[test]
fn checkpoint_restores_all_frames() {
    let mut p = Project::new(2, 2, None).unwrap();
    draw_marker(&mut p, R);
    p.frame_add(None, None, None).unwrap();
    p.checkpoint_save("cp").unwrap();
    p.frame_remove(0).unwrap();
    draw_marker(&mut p, B);
    p.checkpoint_restore("cp").unwrap();
    assert_eq!(p.frames.len(), 2);
    assert_eq!(p.frames[0].layers[0].pixels[0], R);
    assert_eq!(p.active_frame_index(), 1);
    assert_eq!(marker(&p), Color::TRANSPARENT);
}

#[test]
fn history_survives_file_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.paint");
    let mut p = Project::new(2, 2, None).unwrap();
    draw_marker(&mut p, R);
    p.checkpoint_save("cp").unwrap();
    p.save(&path).unwrap();
    // 別プロセス相当: 読み直して undo / checkpoint が機能する
    let mut p2 = Project::load(&path).unwrap();
    assert_eq!(marker(&p2), R);
    assert_eq!(p2.undo(1).unwrap(), 1);
    assert_eq!(marker(&p2), Color::TRANSPARENT);
    assert!(p2.checkpoint("cp").is_ok());
    p2.save(&path).unwrap();
    let mut p3 = Project::load(&path).unwrap();
    assert_eq!(p3.redo(1).unwrap(), 1);
    assert_eq!(marker(&p3), R);
}

#[test]
fn entry_json_roundtrip_covers_all_variants() {
    let mut p = Project::new(2, 2, None).unwrap();
    let before = p.take_snapshot();
    p.add_layer("top", None).unwrap();
    p.layers[0].pixels[0] = R; // sparse
    for i in 0..4 {
        p.layers[1].pixels[i] = B; // dense
    }
    p.palette_add("blue", B).unwrap();
    p.record_history(before);
    let entry = p.history.undo.last().unwrap();
    let json = serde_json::to_string(entry).unwrap();
    let restored: HistoryEntry = serde_json::from_str(&json).unwrap();
    assert_eq!(&restored, entry);
}
