use super::*;

const TWO: &str = "-- MySQL dump\n\
/*!40000 DROP DATABASE IF EXISTS `shop`*/;\n\
CREATE DATABASE /*!32312 IF NOT EXISTS*/ `shop` /*!40100 DEFAULT CHARACTER SET utf8mb4 */;\n\
USE `shop`;\n\
CREATE TABLE `orders` (\n  `id` int\n);\n\
INSERT INTO `orders` VALUES (1,'USE `mysql`;');\n\
CREATE DATABASE `mysql`;\n\
USE `mysql`;\n\
CREATE TABLE `user` (a int);\n\
CREATE DATABASE `we``ird`;\n\
USE `we``ird`;\n\
CREATE TABLE `t` (a int);\n\
DELIMITER ;;\n\
CREATE PROCEDURE `p`()\n\
CREATE TABLE `in_a_routine` (a int) ;;\n\
DELIMITER ;\n\
USE `shop`;\n\
/*!50001 CREATE VIEW `v` AS SELECT 1*/;\n\
-- Dump completed";

fn pass(text: &str, mode: Mode, step: usize) -> (String, SqlLines<Vec<u8>>) {
    let mut lines = SqlLines::new(Vec::new(), mode);
    for part in text.as_bytes().chunks(step) {
        if lines.write_all(part).is_err() {
            break;
        }
    }
    if lines.refused.is_none() {
        let _ = lines.finish();
    }
    (String::from_utf8(lines.out.clone()).unwrap(), lines)
}

#[test]
fn every_database_of_a_dump_gets_a_scratch_name_and_none_keeps_its_own() {
    let wanted = "-- MySQL dump\n\
CREATE DATABASE `t_1`;\nUSE `t_1`;\n\
CREATE TABLE `orders` (\n  `id` int\n);\n\
INSERT INTO `orders` VALUES (1,'USE `mysql`;');\n\
CREATE DATABASE `t_2`;\nUSE `t_2`;\n\
CREATE TABLE `t` (a int);\n\
DELIMITER ;;\n\
CREATE PROCEDURE `p`()\n\
CREATE TABLE `in_a_routine` (a int) ;;\n\
DELIMITER ;\n\
USE `t_1`;\n\
/*!50001 CREATE VIEW `v` AS SELECT 1*/;\n\
-- Dump completed";
    for step in [1, 3, 64, 1 << 20] {
        let (text, lines) = pass(TWO, Mode::Rename("t".to_string()), step);
        assert_eq!(text, wanted, "in steps of {step}");
        assert_eq!(lines.tables, 2);
        let names: Vec<(&str, &str)> = lines.databases.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
        assert_eq!(names, [("shop", "t_1"), ("we`ird", "t_2")]);
    }
}

#[test]
fn a_dump_of_one_database_goes_through_as_it_is() {
    let long = format!("INSERT INTO `a` VALUES ('{}');\n", "x".repeat(20_000));
    let text = format!("CREATE TABLE `a` (b text);\n{long}{long}\n\n-- end\n");
    for step in [1, LOOK - 1, LOOK, LOOK + 1, 1 << 20] {
        for mode in [Mode::Pick("any".to_string()), Mode::Rename("t".to_string())] {
            let (out, lines) = pass(&text, mode, step);
            assert_eq!(out, text, "in steps of {step}");
            assert!(lines.databases.is_empty() && lines.refused.is_none() && lines.tables == 1);
        }
    }
}

#[test]
fn a_restore_into_one_name_gets_the_statements_of_that_database_only() {
    let wanted = "-- MySQL dump\nCREATE TABLE `t` (a int);\nDELIMITER ;;\nCREATE PROCEDURE `p`()\nCREATE TABLE `in_a_routine` (a int) ;;\nDELIMITER ;\n";
    for step in [1, 16, 1 << 20] {
        let (out, lines) = pass(TWO, Mode::Pick("we`ird".to_string()), step);
        assert_eq!(out, wanted, "in steps of {step}");
        assert!(lines.refused.is_none());
        let names: Vec<&str> = lines.databases.iter().map(|(a, _)| a.as_str()).collect();
        assert_eq!(names, ["shop", "mysql", "we`ird"]);
    }
    let (out, _) = pass(TWO, Mode::Pick("nothere".to_string()), 64);
    assert_eq!(out, "-- MySQL dump\n");
}

#[test]
fn capitals_and_the_other_word_for_a_database_change_nothing() {
    let text = "drop schema `live`;\nCreate  Database `live`;\nuse `live`;\nCREATE TABLE `a` (b int);\nalter database `live` CHARACTER SET latin1;\n";
    let (out, _) = pass(text, Mode::Rename("t".to_string()), 7);
    assert_eq!(out, "CREATE DATABASE `t_1`;\nUSE `t_1`;\nCREATE TABLE `a` (b int);\nalter database  CHARACTER SET latin1;\n");
    let (out, _) = pass(text, Mode::Pick("live".to_string()), 7);
    assert_eq!(out, "CREATE TABLE `a` (b int);\nalter database  CHARACTER SET latin1;\n");
}

/// As mariadb-dump 11.4 writes them.
const REACHES_OUT: &str = "SET GLOBAL gtid_slave_pos='0-7-716';\n\
SET @@GLOBAL.GTID_PURGED=/*!80000 '+'*/ 'a:1-5,\nb:1-7';\n\
CHANGE MASTER TO MASTER_LOG_FILE='x', MASTER_LOG_POS=1;\n\
CREATE TABLE `c` (\n  `pid` int,\n  KEY `k` (`pid`),\n\
\x20\x20CONSTRAINT `f1` FOREIGN KEY (`pid`, `x`) REFERENCES `live`.`parent` (`id`, `x`) ON DELETE CASCADE,\n\
\x20\x20CONSTRAINT `f2` FOREIGN KEY (`pid`) REFERENCES `own` (`id`)\n) ENGINE=InnoDB;\n\
/*!50001 CREATE VIEW `v` AS SELECT\n 1 AS `n` */;\n\
/*!50106 DROP EVENT IF EXISTS `ev` */;\n\
DELIMITER ;;\n\
/*!50106 CREATE*/ /*!50117 DEFINER=`root`@`localhost`*/ /*!50106 EVENT `ev` ON SCHEDULE EVERY 1 SECOND DO begin\n\
insert into live.t values (1);\nend */ ;;\n\
/*!50003 CREATE*/ /*!50017 DEFINER=`ro``ot`@`%`*/ /*!50003 TRIGGER tr before insert on c for each row set new.pid = 1 */;;\n\
CREATE DEFINER=`root`@`localhost` PROCEDURE `p`()\nbegin\nselect 1;\nend ;;\n\
DELIMITER ;\n\
/*!50001 DROP VIEW IF EXISTS `v`*/;\n\
/*!50001 CREATE ALGORITHM=UNDEFINED */\n/*!50013 DEFINER=`root`@`localhost` SQL SECURITY DEFINER */\n\
/*!50001 VIEW `v` AS select count(0) AS `n` from `other`.`t` */;\n\
CREATE TABLE `last` (a int);\n";

#[test]
fn a_scratch_copy_goes_without_what_reaches_out_of_it() {
    let wanted = "CREATE TABLE `c` (\n  `pid` int,\n  KEY `k` (`pid`),\n\
\x20\x20KEY (`pid`, `x`),\n\
\x20\x20CONSTRAINT `f2` FOREIGN KEY (`pid`) REFERENCES `own` (`id`)\n) ENGINE=InnoDB;\n\
/*!50001 CREATE VIEW `v` AS SELECT\n 1 AS `n` */;\n\
/*!50106 DROP EVENT IF EXISTS `ev` */;\n\
DELIMITER ;;\n\
/*!50003 CREATE*/ /*!50017 */ /*!50003 TRIGGER tr before insert on c for each row set new.pid = 1 */;;\n\
CREATE  PROCEDURE `p`()\nbegin\nselect 1;\nend ;;\n\
DELIMITER ;\n\
CREATE TABLE `last` (a int);\n";
    for step in [1, 13, 1 << 20] {
        let (out, lines) = pass(REACHES_OUT, Mode::Rename("t".to_string()), step);
        assert_eq!(out, wanted, "in steps of {step}");
        assert_eq!((lines.left_out, lines.tables, lines.refused), (3, 2, None), "a foreign key, an event and a view");
    }
}

#[test]
fn triggers_and_functions_stay_out_where_the_user_may_not_make_them() {
    let text = "DELIMITER ;;\n/*!50003 CREATE*/ /*!50017 DEFINER=`r`@`%`*/ /*!50003 TRIGGER tr after insert on c for each row\nset @a = 1 */;;\n\
CREATE DEFINER=`r`@`%` FUNCTION `f`() RETURNS int(11)\nreturn 1 ;;\nCREATE DEFINER=`r`@`%` PROCEDURE `p`()\nselect 1 ;;\nDELIMITER ;\nCREATE TABLE `t` (a int);\n";
    let mut lines = SqlLines::new(Vec::new(), Mode::Rename("t".to_string()));
    lines.without_triggers = true;
    lines.write_all(text.as_bytes()).unwrap();
    lines.finish().unwrap();
    assert_eq!(String::from_utf8(lines.out).unwrap(), "DELIMITER ;;\nCREATE  PROCEDURE `p`()\nselect 1 ;;\nDELIMITER ;\nCREATE TABLE `t` (a int);\n");
    assert_eq!((lines.left_out, lines.tables), (2, 1));
}

#[test]
fn a_real_restore_keeps_events_and_views_and_leaves_the_server_alone() {
    let (out, lines) = pass(REACHES_OUT, Mode::Pick("shop".to_string()), 64);
    let server = REACHES_OUT.find("CREATE TABLE `c`").unwrap();
    assert_eq!(out, REACHES_OUT[server..]);
    assert_eq!(lines.left_out, 0);
}

#[test]
fn a_statement_whose_end_is_missed_stops_the_restore() {
    for text in [
        "CHANGE MASTER TO x=1; -- a note\nCREATE TABLE `a` (b int);\n",
        "/*!50001 CREATE ALGORITHM=UNDEFINED */\n/*!50001 VIEW `v` AS select 1 */",
    ] {
        let (_, lines) = pass(text, Mode::Rename("t".to_string()), 9);
        assert_eq!(lines.refused, Some(LOST), "{text}");
    }
}

/// Two databases as `--all` writes them. The routines of `accounts` hold lines that look like
/// statements, and so does an event whose database has another character set by now.
const ROUTINES: &str = "/*M!999999\\- enable the sandbox mode */ \n\
-- MariaDB dump\n\
/*!40101 SET NAMES utf8mb4 */;\n\
\n\
CREATE DATABASE /*!32312 IF NOT EXISTS*/ `accounts`;\n\
\n\
USE `accounts`;\n\
CREATE TABLE `settings` (\n  `k` int DEFAULT NULL\n);\n\
INSERT INTO `settings` VALUES\n(1),\n(2);\n\
DELIMITER ;;\n\
CREATE DEFINER=`root`@`localhost` PROCEDURE `clean`()\n\
begin\n\
/* How to call it:\n\
USE accounts;\n\
USE `accounts`;\n\
call clean();\n\
*/\n\
select k from settings\n\
use index (k)\n\
where k = 1;\n\
drop view if exists old;\n\
drop database gone;\n\
create event e2 on schedule every 1 day do select 1;\n\
end ;;\n\
DELIMITER ;\n\
\n\
CREATE DATABASE /*!32312 IF NOT EXISTS*/ `blog`;\n\
\n\
USE `blog`;\n\
CREATE TABLE `posts` (\n  `id` int\n);\n\
DELIMITER ;;\n\
ALTER DATABASE `blog` CHARACTER SET utf8mb3 COLLATE utf8mb3_bin ;;\n\
/*!50003 SET sql_mode = '' */ ;;\n\
/*!50106 CREATE*/ /*!50117 DEFINER=`root`@`localhost`*/ /*!50106 EVENT `ev` ON SCHEDULE EVERY 1 DAY DO select 1 */ ;;\n\
ALTER DATABASE `blog` CHARACTER SET utf8mb4 COLLATE utf8mb4_bin ;;\n\
CREATE DEFINER=`root`@`localhost` PROCEDURE `tidy`()\n\
begin\n\
-- USE accounts;\n\
USE `accounts`;\n\
drop view if exists old;\n\
end ;;\n\
DELIMITER ;\n\
\n\
-- Dump completed\n";

const BLOG: &str = "CREATE TABLE `posts` (\n  `id` int\n);\n\
DELIMITER ;;\n\
ALTER DATABASE  CHARACTER SET utf8mb3 COLLATE utf8mb3_bin ;;\n\
/*!50003 SET sql_mode = '' */ ;;\n\
/*!50106 CREATE*/ /*!50117 DEFINER=`root`@`localhost`*/ /*!50106 EVENT `ev` ON SCHEDULE EVERY 1 DAY DO select 1 */ ;;\n\
ALTER DATABASE  CHARACTER SET utf8mb4 COLLATE utf8mb4_bin ;;\n\
CREATE DEFINER=`root`@`localhost` PROCEDURE `tidy`()\n\
begin\n\
-- USE accounts;\n\
USE `accounts`;\n\
drop view if exists old;\n\
end ;;\n\
DELIMITER ;\n\
\n\
-- Dump completed\n";

/// A line `USE accounts;` in the routine of another database once led a restore into that database.
#[test]
fn the_body_of_a_routine_decides_nothing() {
    let head = &ROUTINES[..ROUTINES.find("CREATE DATABASE").unwrap()];
    for step in [1, 17, 1 << 20] {
        let (out, lines) = pass(ROUTINES, Mode::Pick("blog".to_string()), step);
        assert_eq!(out, format!("{head}\n{BLOG}"), "in steps of {step}");
        assert_eq!((lines.refused, lines.tables), (None, 1));
        let names: Vec<&str> = lines.databases.iter().map(|(a, _)| a.as_str()).collect();
        assert_eq!(names, ["accounts", "blog"]);
    }
    let (out, lines) = pass(ROUTINES, Mode::Pick("accounts".to_string()), 64);
    let own = &ROUTINES[ROUTINES.find("CREATE TABLE `settings`").unwrap()..ROUTINES.find("CREATE DATABASE /*!32312 IF NOT EXISTS*/ `blog`").unwrap()];
    assert_eq!(out, format!("{head}\n{own}\n"), "every line of the routine is still there");
    assert!(lines.refused.is_none());
}

#[test]
fn a_scratch_copy_keeps_the_whole_routine_and_loses_the_event() {
    let (out, lines) = pass(ROUTINES, Mode::Rename("t".to_string()), 23);
    assert!(lines.refused.is_none());
    assert_eq!((lines.tables, lines.left_out), (2, 1));
    assert!(out.contains("CREATE  PROCEDURE `clean`()\nbegin\n/* How to call it:\nUSE accounts;\nUSE `accounts`;\n") && out.contains("drop database gone;\ncreate event e2"), "{out}");
    assert!(out.contains("ALTER DATABASE  CHARACTER SET utf8mb3") && !out.contains("EVENT `ev`") && !out.contains("`blog`"), "{out}");
    assert_eq!(out.matches("CREATE DATABASE `t_").count(), 2);
}

/// `--set-gtid-purged=COMMENTED` of mysqldump writes a comment without a `;` at its end. What comes
/// behind it is a statement of its own.
#[test]
fn a_comment_of_its_own_hides_no_statement() {
    for comment in ["/* SET @@GLOBAL.GTID_PURGED='a:1-5';*/\n", "/* SET @@GLOBAL.GTID_PURGED='a:1-5,\nb:1-7';*/\n"] {
        let text = format!("{comment}/*!40000 DROP DATABASE IF EXISTS `a`*/;\nCREATE DATABASE `a`;\nUSE `a`;\nCREATE TABLE `t` (a int);\nUSE `b`;\nCREATE TABLE `u` (a int);\n");
        for step in [1, 40, 1 << 20] {
            let (out, lines) = pass(&text, Mode::Pick("b".to_string()), step);
            assert_eq!(out, format!("{comment}CREATE TABLE `u` (a int);\n"));
            assert!(lines.refused.is_none());
        }
    }
    // Were a statement ever taken for the rest of another one, it does not go on.
    let (out, lines) = pass("SET @a = 1\n/*!40000 DROP DATABASE IF EXISTS `a`*/;\n", Mode::Pick("b".to_string()), 9);
    assert!(lines.refused == Some(LOST) && !out.contains("DROP"), "{out}");
}

#[test]
fn a_database_is_named_with_and_without_quotes() {
    let text = "CREATE TABLE `t` (a int);\nUSE mysql;\nINSERT INTO user VALUES (1);\n";
    let (out, lines) = pass(text, Mode::Rename("s".to_string()), 5);
    assert_eq!((out.as_str(), lines.refused), ("CREATE TABLE `t` (a int);\n", None));
    let (_, lines) = pass("USE my sql;\n", Mode::Rename("s".to_string()), 5);
    assert!(lines.refused.is_some());
}

/// An example with `;;` in the comment of a routine ends the statement here, before its end. The lines
/// behind it are still lines of the routine.
#[test]
fn a_routine_with_the_mark_in_a_comment_keeps_its_lines() {
    let text = "DELIMITER ;;\nCREATE PROCEDURE `p`()\nbegin\n/* DELIMITER ;;\nselect 1;;\n*/\ndrop database old;\ncreate database old;\nset global x = 1;\nend ;;\nDELIMITER ;\n";
    let (out, lines) = pass(text, Mode::Pick("any".to_string()), 11);
    assert_eq!((out.as_str(), lines.refused), (text, None));
}

/// Forms that mysqldump never writes. Each switches the database in the client, and the lines behind it
/// would run there.
#[test]
fn a_use_in_disguise_is_refused() {
    let long = format!("/* {} */ USE victim;\n", "x".repeat(LOOK));
    let forms = [
        "USE/**/victim;\n",
        "use/**/victim;\n",
        "USE/*x*/victim;\n",
        "USE/*!*/victim;\n",
        "USE/**/`victim`;\n",
        "USE /**/victim;\n",
        "USE `victim`/**/;\n",
        "USE `victim`; DELETE FROM t;\n",
        "USE victim; DELETE FROM t;\n",
        "USE\nvictim;\n",
        "USE\n`victim`;\n",
        "/*!USE victim*/;\n",
        "/*!50000 USE `victim`*/;\n",
        "/* x */ USE victim;\n",
        "/* x\n*/ USE victim;\n",
        "/* x */ /* y */ USE victim;\n",
        long.as_str(),
    ];
    for form in forms {
        for mode in [Mode::Pick("dst".to_string()), Mode::Rename("t".to_string())] {
            for step in [1, 1 << 20] {
                let scratch = matches!(mode, Mode::Rename(_));
                let mode = if scratch { Mode::Rename("t".to_string()) } else { Mode::Pick("dst".to_string()) };
                let (out, lines) = pass(&format!("{form}DELETE FROM t;\n"), mode, step);
                assert!(lines.refused.is_some(), "{form:?} went by: {out}");
                assert!(!out.contains("DELETE") && !out.to_ascii_lowercase().contains("victim"), "{form:?}: {out}");
            }
        }
    }
    // The honest forms, with a tab or more spaces too.
    for form in ["USE `victim`;\n", "USE victim;\n", "use  victim ;\n", "USE\t`vic``tim`;\n"] {
        let (out, lines) = pass(&format!("{form}DELETE FROM t;\n"), Mode::Pick("dst".to_string()), 7);
        assert_eq!((out.as_str(), lines.refused, lines.databases.len()), ("", None, 1), "{form:?}");
    }
}

/// The names of TiDB 8.5.8, and some of the dumps that MySQL 8 and MariaDB 11 write.
#[test]
fn a_collation_that_the_server_does_not_know_gets_its_nearest_name_and_no_row_changes() {
    let known: Vec<String> = ["utf8_general_ci", "utf8_unicode_ci", "utf8mb4_bin", "utf8mb4_general_ci", "utf8mb4_unicode_ci", "utf8mb4_0900_ai_ci"].map(str::to_string).to_vec();
    let dump = "/*!50503 SET NAMES utf8mb4 */;\n\
CREATE TABLE `wp_terms` (\n\
  `name` varchar(200) COLLATE utf8mb4_unicode_520_ci NOT NULL DEFAULT '',\n\
  `COLLATE utf8mb4_unicode_520_ci` text CHARACTER SET utf8mb4 COLLATE utf8mb4_bin COMMENT 'it''s \\' COLLATE utf8mb4_unicode_520_ci',\n\
  `b` text COLLATE utf8mb4_0900_as_cs, `c` text COLLATE utf8mb4_0900_ai_ci\n\
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_uca1400_ai_ci;\n\
INSERT INTO `wp_terms` VALUES ('SET x COLLATE utf8mb4_unicode_520_ci');\n\
/*!50003 SET collation_connection  = utf8mb4_unicode_520_ci */ ;\n\
DELIMITER ;;\n\
CREATE FUNCTION `f`() RETURNS int\n\
SELECT 'a' COLLATE utf8mb4_unicode_520_ci ;;\n\
DELIMITER ;\n\
ALTER DATABASE `shop` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_520_ci ;\n";
    let wanted = dump
        .replacen("`name` varchar(200) COLLATE utf8mb4_unicode_520_ci", "`name` varchar(200) COLLATE utf8mb4_unicode_ci", 1)
        .replacen("COLLATE=utf8mb4_uca1400_ai_ci", "COLLATE=utf8mb4_unicode_ci", 1)
        .replacen("collation_connection  = utf8mb4_unicode_520_ci", "collation_connection  = utf8mb4_unicode_ci", 1)
        .replacen("ALTER DATABASE `shop` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_520_ci", "ALTER DATABASE  CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci", 1);
    for step in [1, 7, 1 << 20] {
        let mut lines = SqlLines::new(Vec::new(), Mode::Pick("shop".to_string()));
        lines.known.clone_from(&known);
        dump.as_bytes().chunks(step).for_each(|part| lines.write_all(part).unwrap());
        lines.finish().unwrap();
        assert_eq!(String::from_utf8(lines.out).unwrap(), wanted, "in steps of {step}");
        assert_eq!(lines.replaced, ["utf8mb4_unicode_520_ci", "utf8mb4_uca1400_ai_ci"]);
    }
    // A server that knows them, that does not say, or that has nothing near them.
    for known in [vec!["utf8mb4_unicode_520_ci", "uca1400_ai_ci", "utf8mb4_0900_ai_ci", "utf8mb4_unicode_ci"], vec![], vec!["latin1_bin"]] {
        let mut lines = SqlLines::new(Vec::new(), Mode::Pick("shop".to_string()));
        lines.known = known.into_iter().map(str::to_string).collect();
        lines.write_all(dump.as_bytes()).unwrap();
        lines.finish().unwrap();
        assert!(lines.replaced.is_empty() && String::from_utf8(lines.out).unwrap().contains("COLLATE=utf8mb4_uca1400_ai_ci"));
    }
}
