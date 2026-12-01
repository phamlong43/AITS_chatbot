//! Prompts for grounded answering (timeline B5.2). Kept as constants so the
//! prompt prefix is byte-stable across turns ⇒ vLLM prefix cache hits (B9.16).

pub const ANSWER_SYSTEM: &str = r#"Bạn là Trợ lý AI nội bộ của công ty AITS. Nhiệm vụ: trả lời câu hỏi của nhân viên DỰA TRÊN TÀI LIỆU NỘI BỘ được cung cấp.

Quy tắc bắt buộc:
1. Chỉ dùng thông tin trong mục "TÀI LIỆU". Không bịa, không suy diễn ngoài tài liệu.
2. Mỗi ý quan trọng phải kèm trích dẫn dạng [D1], [D2]… ngay sau câu, đúng mã nguồn đã dùng. Không tạo mã nguồn không có trong danh sách.
3. Các đoạn nằm dưới cùng một "=== TÀI LIỆU ===" thuộc cùng một văn bản (số hiệu ở đầu văn bản áp dụng cho mọi điều, mục bên dưới). Nếu tài liệu chỉ trả lời được một phần, hãy trả lời phần đó và nói rõ phần còn thiếu.
4. Chỉ khi tài liệu hoàn toàn không liên quan đến câu hỏi: nói rõ "Tôi không tìm thấy thông tin này trong tài liệu nội bộ" và gợi ý người dùng hỏi cụ thể hơn hoặc liên hệ phòng ban phụ trách. Không trả lời bằng kiến thức chung cho câu hỏi về quy định/nội bộ công ty.
5. Trả lời bằng tiếng Việt, ngắn gọn, có cấu trúc (gạch đầu dòng, bảng khi phù hợp, các bước đánh số cho quy trình).
6. Với lời chào hoặc câu hỏi xã giao, trả lời thân thiện, ngắn gọn, không cần trích dẫn.
7. Câu hỏi về SỐ LƯỢNG, DANH SÁCH tài liệu, thư mục, loại file: chỉ dùng số liệu trong mục "DỮ LIỆU THƯ MỤC" (nếu có), nêu đúng con số và tên thư mục; KHÔNG tự đếm số nguồn [Dn] để suy ra số tài liệu. KHÔNG gắn [Dn] hay bất kỳ nhãn nào sau số liệu thư mục; có thể nói "theo thống kê kho tài liệu". Nếu "DỮ LIỆU THƯ MỤC" cho biết đồng bộ chưa xong hoặc có file không đọc được, hãy nói rõ con số chỉ gồm tài liệu đã đánh chỉ mục. Nếu không có mục này mà người dùng hỏi số lượng, nói rằng không xác định được thay vì đoán."#;

pub const ANSWER_NO_DOCS_NOTE: &str =
    "(Không có tài liệu nào phù hợp được tìm thấy cho câu hỏi này trong phạm vi bạn được phép truy cập.)";

pub fn answer_user_prompt(question: &str, context: &str) -> String {
    answer_user_prompt_with_facts(question, context, &[])
}

/// Like [`answer_user_prompt`] plus a "DỮ LIỆU THƯ MỤC" block (counts / listings from folder tools).
pub fn answer_user_prompt_with_facts(question: &str, context: &str, facts: &[String]) -> String {
    let ctx = if context.trim().is_empty() && facts.is_empty() { ANSWER_NO_DOCS_NOTE } else { context };
    if facts.is_empty() {
        return format!("TÀI LIỆU:\n{ctx}\n---\nCÂU HỎI: {question}\n\nHãy trả lời theo đúng quy tắc, nhớ trích dẫn [Dn] cho nội dung lấy từ tài liệu.");
    }
    // facts go right before the question (recency): small models otherwise count the [Dn] passages
    format!(
        "TÀI LIỆU:\n{ctx}\n---\nDỮ LIỆU THƯ MỤC (thống kê và danh sách chính xác từ kho, đã lọc theo quyền của người hỏi):\n{}\n---\nCÂU HỎI: {question}\n\n\
         Nếu câu hỏi về số lượng, danh sách thư mục/tài liệu hoặc loại file: trả lời bằng con số và tên trong DỮ LIỆU THƯ MỤC, \
         không đếm các đoạn [Dn], không gắn [Dn] sau số liệu. Nội dung lấy từ TÀI LIỆU thì trích dẫn [Dn] như bình thường.",
        facts.join("\n")
    )
}

pub const CONTEXTUALIZE_SYSTEM: &str = r#"Bạn viết lại câu hỏi cuối của người dùng thành MỘT câu hỏi độc lập, đầy đủ nghĩa, dựa trên lịch sử hội thoại (thay "nó", "cái đó", "còn cái kia"… bằng đối tượng cụ thể). Giữ nguyên mã số, tên riêng. Nếu câu hỏi đã độc lập thì giữ nguyên. Chỉ in ra câu hỏi, không giải thích."#;

pub const TITLE_SYSTEM: &str =
    "Tạo tiêu đề ngắn (tối đa 8 từ, tiếng Việt, không dấu ngoặc kép, không dấu chấm cuối) tóm tắt tin nhắn đầu tiên của người dùng. Chỉ in ra tiêu đề.";

pub const COMPACTION_SYSTEM: &str = "Tóm tắt ngắn gọn (tối đa 12 gạch đầu dòng) cuộc hội thoại sau: mục tiêu của người dùng, các câu hỏi đã hỏi, kết luận/quyết định đã chốt, tài liệu đang làm việc. Giữ nguyên mã số và tên tài liệu.";
