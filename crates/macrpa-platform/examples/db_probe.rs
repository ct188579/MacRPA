use macrpa_core::database::{run_exec, run_query, DbConn};

fn main() {
    let conn = DbConn::sqlite("/tmp/macrpa-db-test.db");
    let t = run_query(&conn, "select name, price from t order by price desc").expect("查询失败");
    println!("查询 {} 行", t.len());
    for (i, r) in t.rows.iter().enumerate() {
        println!("  row{i}: {:?} / {:?}", r[0], r[1]);
    }
    assert_eq!(t.len(), 2);
    assert_eq!(t.get_by_name(0, "name").and_then(|v| v.as_str()), Some("键盘"));

    run_exec(&conn, "update t set price = 999 where name = '鼠标'").expect("执行失败");
    let t2 = run_query(&conn, "select price from t where name = '鼠标'").expect("复查失败");
    assert_eq!(t2.get_by_name(0, "price").and_then(|v| v.as_str()), Some("999"));
    println!("✓ exec 更新后复查正确");
    println!("全部通过");
}
