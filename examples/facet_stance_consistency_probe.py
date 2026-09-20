"""Same stance probe, Director-only consistency intervention; <=8 paid calls."""
import facet_stance_probe as stance

stance.base.RULES += """
态度与行动一致性：need_stance、other_stance是本候选的语义约束，approach与action必须落实它们。不是先写一项惯常行动，再用态度标签美化它。
若选择协商或给对方回应空间，行动应提出可答应、拒绝或调整的邀请，不能同时宣布对方必须服从或已经同行。若选择忽略起哄，不要同时训斥起哄者；若选择承认需求，不要同时以否认需求的理由作为唯一诉求。低声说命令仍是命令，不是商量；在句尾留问号也不自动构成协商。
命令、反击、掩饰与逞强并非一律禁止：在它们符合人物与当前情境、且本候选明确选择这种态度时可以保留。不要为通过检查把所有候选改成客气请求。
输出前逐项核对具体行动是否兑现已选态度；若冲突，改写行动，无法自然实现则删去该候选，不通过改标签为原有行动辩护。不得借此补造嘉祥已经接受或两人已离开现场。
"""

if __name__ == '__main__':
    stance.base.main('facet-stance-consistency', stance.WRITER)
